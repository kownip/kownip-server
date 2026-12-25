import type { ReactNode } from 'react'
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { OpenItemContext, PlayContext, type PlayFn } from '../player/context'
import { SessionContext, type WatchPartySession } from '../watch-party/session'
import { WatchPartyContext, type WatchParty } from '../watch-party/useWatchParty'
import { expectWire, makeWatchParty, makeMember, makeRoom } from '../watch-party/testing'
import { TitleDetail } from './TitleDetail'
import { type LoadedTitle, loadContinue, loadEpisode, loadMore, loadSeason, loadSeriesEpisodes, loadSeriesProgress, removeFromContinue } from '../queries/titleCalls'
import { progressQuery, seriesProgressQuery } from '../queries/titles'
import { acquisitionClient } from '../testAcquisition'
import { StreamRefresher } from '../events/refresh'

vi.mock('../queries/titleCalls', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../queries/titleCalls')>()),
  loadSeriesEpisodes: vi.fn(async () => ({
    seasons: [{ number: 1, title: 'Season 1', episode_count: 1, available_count: 1 }],
    items: [
      { id: 'e1', series_id: 's1', season_number: 1, number: 1, title: 'Pilot', availability: 'available', playable: true, files: [] },
      { id: 'e2', series_id: 's1', season_number: 1, number: 2, title: 'Second', availability: 'available', playable: true, files: [] },
    ],
  })),
  loadSeriesProgress: vi.fn(async () => ({ items: [], next_episode_id: 'e1' })),
  loadContinue: vi.fn(async () => ({ items: [] })),
  removeFromContinue: vi.fn(async () => undefined),
  loadLibrary: vi.fn(async () => ({ id: 'l1', name: 'Films' })),
  loadMore: vi.fn(async () => []),
  loadEpisode: vi.fn(async () => { throw new Error('not found') }),
  loadSeason: vi.fn(async () => null),
}))

beforeEach(() => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ error: { code: 'not_found', message: 'no' } }), { status: 404 })))
  vi.stubGlobal('scrollTo', vi.fn())
  localStorage.setItem('kow.tip.slash', '1')
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const movie = { kind: 'movie', movie: { id: 'm1', library_id: 'l1', title: 'Dune', year: 2021, genres: [], runtime_s: 7000, files: [{ id: 'f1', playable: true, tracks: [] }], spoken_languages: [], production_companies: [], production_countries: [], keywords: [], ratings: [] } } as unknown as LoadedTitle
const series = { kind: 'series', series: { id: 's1', library_id: 'l1', title: 'Ashfall', year: 2024, genres: [], seasons: [{ id: 'se1', number: 1 }], ratings: [] } } as unknown as LoadedTitle

const sam = makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })
const inRoom = (room = {}, me = makeMember()) => makeWatchParty({ room: makeRoom(room), memberId: me.id, members: [me, sam], send: vi.fn(expectWire) })

const noRetry = { defaultOptions: { queries: { retry: false } } }
function mount(title: LoadedTitle, watchParty: WatchParty | null, play: PlayFn = vi.fn(), { startCollapsed = false, path = '/', acquisition = true, client = acquisition ? acquisitionClient(noRetry) : new QueryClient(noRetry), page }: { page?: ReactNode; startCollapsed?: boolean; path?: string; acquisition?: boolean; client?: QueryClient } = {}) {
  const session: WatchPartySession = { entered: watchParty ? { id: 'r1' } : null, enter: vi.fn(), claim: vi.fn(), release: vi.fn(), exit: vi.fn(), farewell: null, clearFarewell: vi.fn() }
  render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={[path]}>
          <ToastProvider>
            <SessionContext.Provider value={session}>
              <PlayContext.Provider value={play}>
                <WatchPartyContext.Provider value={watchParty}>{page ?? <TitleDetail title={title} startCollapsed={startCollapsed} />}</WatchPartyContext.Provider>
              </PlayContext.Provider>
            </SessionContext.Provider>
          </ToastProvider>
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

test("on the room's title the host's primary button is a plain Play and opens the player", () => {
  const play = vi.fn<PlayFn>()
  const l = inRoom({ item_id: 'm1' })
  mount(movie, l, play)
  fireEvent.click(screen.getByRole('button', { name: /^Play/ }))
  expect(play).toHaveBeenCalledWith(expect.objectContaining({ id: 'm1' }))
  expect(l.send).not.toHaveBeenCalled()
})

/* ---- the admin actions in More ---- */

/** Switches the episodes to the table, as an administrator does, and gives the table. */
const openTable = async () => {
  fireEvent.click(await screen.findByRole('radio', { name: 'Table' }))
  return screen.findByRole('table')
}

const signedInAs = (is_admin: boolean) => vi.stubGlobal('fetch', vi.fn(async (url: string) => String(url).endsWith('/auth/me')
  ? new Response(JSON.stringify({ id: 'u1', username: 'ada', display_name: 'Ada', is_admin }), { status: 200 })
  : new Response(JSON.stringify({ error: { code: 'not_found', message: 'no' } }), { status: 404 })))

/** Opens the More menu (the hero's, or the collapsed header's) and returns it. */
const openDesktopMore = async () => {
  fireEvent.click(await screen.findByRole('button', { name: 'More actions' }))
  return screen.findByRole('menu', { name: 'More actions' })
}
const itemLabels = (menu: HTMLElement) => within(menu).getAllByRole('menuitem').map((item) => item.textContent?.trim())

test('More takes a title off Continue watching, only while it is there', async () => {
  vi.mocked(loadContinue).mockResolvedValue({ items: [{ item_id: 'e2', kind: 'episode', series_id: 's1' }] } as Awaited<ReturnType<typeof loadContinue>>)
  try {
    mount(series, null)
    const menu = await openDesktopMore()
    const entry = await within(menu).findByRole('menuitem', { name: 'Remove from Continue watching' })
    vi.mocked(loadContinue).mockResolvedValue({ items: [] })
    fireEvent.click(entry)
    expect(await screen.findByText('Ashfall is not in Continue watching now.')).toBeInTheDocument()
    expect(removeFromContinue).toHaveBeenCalledWith('e2')
    expect(itemLabels(await openDesktopMore())).not.toContain('Remove from Continue watching')
  } finally { vi.mocked(loadContinue).mockResolvedValue({ items: [] }) }
})

test('the collapsed header has a More menu on the right with the same entries as the hero', async () => {
  signedInAs(true)
  mount(series, null)
  await waitFor(() => expect(fetch).toHaveBeenCalled())
  const hero = await openDesktopMore()
  await waitFor(() => expect(itemLabels(hero)).toContain('Delete'))
  const expected = itemLabels(hero)
  fireEvent.keyDown(hero, { key: 'Escape' })
  await waitFor(() => expect(screen.queryByRole('menu', { name: 'More actions' })).toBeNull())
  fireEvent.click(screen.getByRole('button', { name: 'Collapse hero' }))
  const header = await waitFor(() => { const el = document.querySelector<HTMLElement>('.td-hero-summary'); expect(el).not.toBeNull(); return el! })
  fireEvent.click(within(header).getByRole('button', { name: 'More actions' }))
  const menu = await screen.findByRole('menu', { name: 'More actions' })
  expect(itemLabels(menu)).toEqual(expected)
  fireEvent.click(within(menu).getByRole('menuitem', { name: 'History' }))
  expect(await screen.findByRole('dialog', { name: 'History' })).toBeInTheDocument()
})

test('a series whose list is still loading gives no episode count', () => {
  mount(series, null)
  expect(screen.getByRole('region', { name: 'Episodes' })).not.toHaveTextContent('0 episodes')
})

/* ---- phone width (760px and below) ---- */

const phoneWidth = () => vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
const twoSeasons = { kind: 'series', series: { id: 's1', library_id: 'l1', title: 'Ashfall', year: 2024, genres: ['Drama'], seasons: [{ id: 'se1', number: 1 }, { id: 'se2', number: 2 }], ratings: [] } } as unknown as LoadedTitle
const guide = {
  seasons: [{ number: 1, title: 'Season 1', episode_count: 1, available_count: 1 }, { number: 2, title: 'Season 2', episode_count: 1, available_count: 1 }],
  items: [
    { id: 'e1', series_id: 's1', season_number: 1, number: 1, title: 'Pilot', overview: 'It starts.', air_date: '2024-01-02', runtime_s: 2700, availability: 'available', playable: true, files: [{ id: 'fe1', playable: true, tracks: [] }] },
    { id: 'e2', series_id: 's1', season_number: 1, number: 2, title: 'Second', availability: 'available', playable: true, files: [] },
    { id: 'e3', series_id: 's1', season_number: 2, number: 1, title: 'Return', availability: 'available', playable: true, files: [] },
  ],
}

/** What the server holds: the numbers of the seasons with a file, in a guide of Specials and three seasons. */
function holds(...held: number[]) {
  const seasons = [1, 2, 3, 0].map((n) => ({ number: n, title: n ? `Season ${n}` : 'Specials', episode_count: 2, available_count: held.includes(n) ? 2 : 0 }))
  vi.mocked(loadSeriesEpisodes).mockResolvedValue({
    seasons,
    items: seasons.flatMap((s) => [1, 2].map((n) => ({ id: `s${s.number}e${n}`, series_id: 's1', season_number: s.number, number: n, title: `Part ${s.number}.${n}`,
      availability: s.available_count ? 'available' : 'missing', playable: s.available_count > 0, files: [] }))),
  } as never)
  return { kind: 'series', series: { ...(series as { series: object }).series, seasons: seasons.map((s) => ({ ...s, id: `se${s.number}` })) } } as unknown as LoadedTitle
}
const chosenSeason = (name: string) => screen.findByRole('button', { name: new RegExp(`^${name}\\b`), pressed: true })

test.each([
  ['a later season', [2, 3], 'Season 2', 'Play S2·E1'],
  ['only Specials', [0], 'Specials', 'Play S0·E1'],
])('a series that holds %s opens on it, with its Play', async (_, held, season, label) => {
  vi.mocked(loadSeriesProgress).mockResolvedValueOnce({ items: [], skipped: [] })
  mount(holds(...held), null)
  expect(await screen.findByRole('button', { name: label })).toBeInTheDocument()
  expect(await chosenSeason(season)).toBeInTheDocument()
})

test('a series without any file opens on its first season and says why there is no Play', async () => {
  vi.mocked(loadSeriesProgress).mockResolvedValueOnce({ items: [], skipped: [] })
  mount(holds(), null)
  expect(await screen.findByText('No episode of this series is on the server, so there is nothing to play.')).toBeInTheDocument()
  expect(await chosenSeason('Season 1')).toBeInTheDocument()
})

test('a series opens on the season of the episode to watch next, and a change of that does not move the page', async () => {
  vi.mocked(loadSeriesProgress).mockResolvedValueOnce({ items: [], next_episode_id: 's2e1', skipped: [] })
  const client = acquisitionClient(noRetry)
  mount(holds(1, 2, 3), null, undefined, { client })
  expect(await screen.findByRole('button', { name: 'Play S2·E1' })).toBeInTheDocument()
  expect(await chosenSeason('Season 2')).toBeInTheDocument()
  vi.mocked(loadSeriesProgress).mockResolvedValueOnce({ items: [], next_episode_id: 's3e1', skipped: [] })
  await act(() => client.invalidateQueries({ queryKey: seriesProgressQuery('s1').queryKey }))
  expect(await chosenSeason('Season 2')).toBeInTheDocument()
})

test('a series opens on the season of its episode in Continue watching, not on that of the episode after it', async () => {
  vi.mocked(loadContinue).mockResolvedValueOnce({ items: [{ item_id: 's1e2', kind: 'episode', series_id: 's1', season_number: 1, episode_number: 2, next_episode: { id: 's2e1', series_id: 's1', season_id: 'se2' } }] } as never)
  vi.mocked(loadSeriesProgress).mockResolvedValueOnce({ items: [{ episode_id: 's1e2', position_ms: 600_000, duration_ms: 2_000_000, watched: false }], next_episode_id: 's1e2', skipped: [] })
  mount(holds(1, 2), null)
  expect(await screen.findByRole('button', { name: 'Resume S1·E2' })).toBeInTheDocument()
  expect(await chosenSeason('Season 1')).toBeInTheDocument()
})

test('the season of the episode in the address wins; when it has no file, Play starts the episode to go on with', async () => {
  vi.mocked(loadSeriesProgress).mockResolvedValueOnce({ items: [], next_episode_id: 's2e1', skipped: [] })
  vi.mocked(loadEpisode).mockResolvedValueOnce({ id: 's3e1', series_id: 's1', season_id: 'se3', number: 1, title: 'Part 3.1' } as never)
  mount(holds(2), null, undefined, { path: '/title/s1?episode=s3e1' })
  expect(await chosenSeason('Season 3')).toBeInTheDocument()
  expect(await screen.findByRole('button', { name: 'Play S2·E1' })).toBeInTheDocument()
})

test('phone: tapping the chosen season chip again opens the season details', async () => {
  phoneWidth()
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  mount(twoSeasons, null)
  await screen.findByRole('button', { name: /Pilot/ })
  // A chip that is not chosen only chooses its season.
  fireEvent.click(screen.getByRole('button', { name: /^Season 2\b/ }))
  await screen.findByRole('button', { name: /Return/ })
  expect(screen.queryByRole('dialog')).toBeNull()
  // The chosen one opens its details.
  fireEvent.click(screen.getByRole('button', { name: /^Season 2\b/ }))
  expect(await screen.findByRole('dialog', { name: 'Ashfall · Season 2' })).toBeInTheDocument()
})

test('phone: in a room, the host plays an episode from the sheet through the room', async () => {
  phoneWidth()
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  const play = vi.fn<PlayFn>()
  const l = inRoom({ item_id: null, file_id: null, phase: 'idle' })
  mount(twoSeasons, l, play)
  fireEvent.click(await screen.findByRole('button', { name: /Second/ }))
  fireEvent.click(within(await screen.findByRole('dialog', { name: 'S1 · E2' })).getByRole('button', { name: 'Play' }))
  await waitFor(() => expect(l.send).toHaveBeenLastCalledWith({ t: 'set_item', item_id: 'e2' })) // after the read of the saved place
  expect(play).not.toHaveBeenCalled()
})

test('phone: a part watched episode shows its progress and time left once, inside Resume', async () => {
  phoneWidth()
  vi.mocked(loadSeriesEpisodes).mockResolvedValue({ ...guide, items: guide.items.map((e) => e.id === 'e1' ? { ...e, files: [{ id: 'f1', playable: true, tracks: [{ type: 'video', codec: 'h264', width: 3840, height: 2160 }, { type: 'audio', codec: 'aac', channels: 2, default: true }] }] } : e) } as never)
  vi.mocked(loadSeriesProgress).mockResolvedValueOnce({ items: [{ episode_id: 'e1', position_ms: 1_200_000, duration_ms: 2_700_000, watched: false }], next_episode_id: 'e1' } as never)
  mount(twoSeasons, null)
  fireEvent.click(await screen.findByRole('button', { name: /Pilot/ }))
  const sheet = await screen.findByRole('dialog', { name: 'S1 · E1' })
  await waitFor(() => expect(within(sheet).getByRole('button', { name: 'Resume 25 min left' })).toBeInTheDocument())
  expect(sheet.textContent!.match(/left/g)).toHaveLength(1)
  expect(sheet.querySelectorAll('.td-prog')).toHaveLength(0) // no bar of its own: the one in Resume
  const bar = within(sheet).getByRole('button', { name: /^Resume/ }).querySelector<HTMLElement>('.la-bar > i')
  expect(bar?.style.width).toBe(`${(1_200_000 / 2_700_000) * 100}%`)
  expect(within(sheet).getByRole('button', { name: 'Play from beginning' })).toHaveClass('la-act') // in the icon row, beside Watched
  // The file's facts are in the sheet's File section, not behind More.
  expect(within(sheet).getByRole('region', { name: 'File' })).toHaveTextContent('h264')
  fireEvent.click(within(sheet).getByRole('button', { name: 'More' }))
  const menu = await screen.findByRole('menu', { name: 'More for this episode' })
  expect(within(menu).queryByRole('menuitem', { name: /Details|File info/ })).toBeNull()
})

/* ---- episode details ---- */

const credit = (name: string, extra: object) => ({ provider: 'tmdb', provider_id: name, credit_id: name, name, original_name: name, gender: 0, known_for_department: '', popularity: 0, profile_url: '', character: '', department: '', job: '', order: null, episode_count: 0, ...extra })
const fullPilot = {
  id: 'e1', title: 'Pilot', external_ids: { imdb: 'tt123' }, files: [],
  cast: [credit('Ana Lead', { character: 'Mara', order: 0 }), credit('Gus Guest', { character: 'Visitor', order: 500 })],
  crew: [credit('Dee Rector', { department: 'Directing', job: 'Director' }), credit('Wren Writer', { department: 'Writing', job: 'Writer' })],
}

test('wide: a title opens the details panel with the credits; Next steps to the next episode; the row has no description toggle', async () => {
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  vi.mocked(loadEpisode).mockImplementation(async (id) => (id === 'e1' ? fullPilot : { ...fullPilot, id, title: 'Second', cast: [], crew: [] }) as never)
  mount(twoSeasons, null)
  const pilot = await waitFor(() => { const r = document.querySelector<HTMLElement>('[data-ep="e1"]'); expect(r).toHaveClass('is-sel'); return r! })
  expect(within(pilot).queryByRole('button', { name: /^Details/ })).toBeNull()
  fireEvent.click(pilot.querySelector('.td-title')!)
  expect(screen.queryByRole('button', { name: /description/ })).toBeNull()
  const panel = await screen.findByRole('dialog', { name: 'S1 · E1 · Pilot' })
  expect(within(panel).getByText('It starts.')).toBeInTheDocument()
  await waitFor(() => expect(within(panel).getByText('Directed by').nextElementSibling).toHaveTextContent('Dee Rector'))
  expect(within(panel).getByText('Written by').nextElementSibling).toHaveTextContent('Wren Writer')
  expect(within(within(panel).getByRole('region', { name: 'Guest stars' })).getByText('Gus Guest')).toBeInTheDocument()
  expect(within(within(panel).getByRole('region', { name: 'Cast' })).getByText('Ana Lead')).toBeInTheDocument()
  expect(within(panel).getByRole('link', { name: 'IMDb' })).toHaveAttribute('href', 'https://www.imdb.com/title/tt123/')
  expect(within(panel).getByRole('button', { name: 'Previous episode' })).toBeDisabled()
  fireEvent.click(within(panel).getByRole('button', { name: 'Next episode' }))
  const next = await screen.findByRole('dialog', { name: 'S1 · E2 · Second' })
  await waitFor(() => expect(within(next).getByText('No cast or crew is known for this episode.')).toBeInTheDocument())
  expect(within(next).getByRole('button', { name: 'Next episode' })).toBeDisabled()
})

/* ---- season details ---- */

const seasonOne = { id: 'se1', series_id: 's1', number: 1, cast: [credit('Sia Season', { character: 'Lead', order: 0 })], crew: [credit('Dee Rector', { department: 'Directing', job: 'Director' })] }

test('wide: a season whose credits fail to load says so and keeps its links', async () => {
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  vi.mocked(loadSeason).mockRejectedValue(new Error('server down'))
  const withTmdb = { kind: 'series', series: { ...(twoSeasons as { series: object }).series, external_ids: { tmdb: '42' } } } as unknown as LoadedTitle
  mount(withTmdb, null)
  fireEvent.click(await screen.findByRole('button', { name: 'Season 1', pressed: true }))
  const panel = await screen.findByRole('dialog', { name: 'Ashfall · Season 1' })
  expect(await within(panel).findByRole('alert')).toHaveTextContent('The cast and crew could not be loaded.')
  expect(within(panel).queryByText(/No cast or crew/)).toBeNull()
  expect(within(panel).getByRole('link', { name: /TMDB/ })).toHaveAttribute('href', 'https://www.themoviedb.org/tv/42/season/1')
})

test('wide: a failed reload of a season keeps the credits it has and shows no error', async () => {
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  vi.mocked(loadSeason).mockReset().mockResolvedValueOnce(seasonOne as never).mockRejectedValue(new Error('server down'))
  mount(twoSeasons, null)
  fireEvent.click(await screen.findByRole('button', { name: 'Season 1', pressed: true }))
  let panel = await screen.findByRole('dialog', { name: 'Ashfall · Season 1' })
  expect(await within(panel).findByText('Sia Season')).toBeInTheDocument()
  fireEvent.click(within(panel).getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Ashfall · Season 1' })).toBeNull())
  // Opening it again reads the season again (the answer is old), and that read fails.
  fireEvent.click(screen.getByRole('button', { name: 'Season 1', pressed: true }))
  panel = await screen.findByRole('dialog', { name: 'Ashfall · Season 1' })
  await waitFor(() => expect(loadSeason).toHaveBeenCalledTimes(2))
  await act(async () => { await Promise.resolve() })
  expect(within(panel).getByText('Sia Season')).toBeInTheDocument()
  expect(within(panel).queryByRole('alert')).toBeNull()
})

test('wide: a missing episode fetches its full details, shows the air date and Not downloaded once in its row', async () => {
  vi.mocked(loadSeriesEpisodes).mockResolvedValue({
    ...guide,
    items: [
      ...guide.items,
      { id: 'e9', series_id: 's1', season_number: 1, number: 9, title: 'Lost', overview: 'Gone.', air_date: '2024-02-03', runtime_s: 1800, availability: 'missing', playable: false, files: [] },
    ],
  } as never)
  vi.mocked(loadEpisode).mockImplementation(async (id) => ({ ...fullPilot, id, title: 'Lost', external_ids: { imdb: 'tt999' } }) as never)
  mount(twoSeasons, null)
  const row = await waitFor(() => { const r = document.querySelector<HTMLElement>('[data-ep="1-9"]'); expect(r).toBeInTheDocument(); return r! })
  // A click beside the title selects the row.
  fireEvent.click(row.querySelector('.td-pick')!)
  await waitFor(() => expect(row).toHaveClass('is-sel'))
  expect(within(row).getAllByText('Not downloaded')).toHaveLength(1)
  fireEvent.click(row.querySelector('.td-title')!)
  const panel = await screen.findByRole('dialog', { name: 'S1 · E9 · Lost' })
  expect(loadEpisode).toHaveBeenCalledWith('e9')
  await waitFor(() => expect(within(panel).getByText('Directed by').nextElementSibling).toHaveTextContent('Dee Rector'))
  expect(within(within(panel).getByRole('region', { name: 'Guest stars' })).getByText('Gus Guest')).toBeInTheDocument()
  expect(within(panel).getByRole('link', { name: 'IMDb' })).toHaveAttribute('href', 'https://www.imdb.com/title/tt999/')
  expect(panel.querySelector('.td-hero-meta')).toHaveTextContent(/2024.*· 30 min · Not downloaded|Feb.*Not downloaded/)
  expect(within(panel).queryByRole('button', { name: /Set Watched|Play/ })).toBeNull()
})

type Call = { method: string; path: string; body: unknown }
/** moss for the monitoring tests: who is signed in, the series' flags, and the two PATCH routes (which can fail).
    `rows` false: a series just added, whose seasons and episodes have no rows yet (`addRows` adds them). */
function monitoringServer({ is_admin = true, fail = false, series = true, rows = true } = {}) {
  const calls: Call[] = []
  let hasRows = rows
  let flags = {
    id: 's1', monitored: series,
    seasons: [{ id: 'se1', series_id: 's1', number: 1, monitored: true }, { id: 'se2', series_id: 's1', number: 2, monitored: false }],
    episodes: [
      { id: 'e1', series_id: 's1', season_id: 'se1', season: 1, number: 1, monitored: true },
      { id: 'e2', series_id: 's1', season_id: 'se1', season: 1, number: 2, monitored: false },
      { id: 'e3', series_id: 's1', season_id: 'se2', season: 2, number: 1, monitored: true },
    ],
  }
  const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) as { monitored: boolean } : undefined
    calls.push({ method, path, body })
    if (path.endsWith('/auth/me')) return json(200, { id: 'u1', username: 'ada', display_name: 'Ada', is_admin })
    if (path === '/api/v1/admin/series/s1/monitoring') return json(200, hasRows ? flags : { ...flags, seasons: [], episodes: [] })
    // Pilot's file: an intro found, and the credits set by hand to none.
    if (path === '/api/v1/admin/segments/series/s1') return json(200, { series_id: 's1', episodes: [{ season_id: 'se1', episode_id: 'e1', episode: 1, file_id: 'fe1', duration_ms: 2_700_000, locked_kinds: ['credits'],
      segments: [{ kind: 'intro', start_ms: 92_000, end_ms: 182_000, final: true, source: 'fingerprint', confidence: 0.9, locked: false }] }] })
    const season = path.match(/^\/api\/v1\/admin\/seasons\/(\w+)$/)?.[1]
    const episode = path.match(/^\/api\/v1\/admin\/episodes\/(\w+)$/)?.[1]
    if ((season || episode) && method === 'PATCH') {
      if (fail) return json(500, { error: { code: 'internal', message: 'boom' } })
      if (season) {
        flags = { ...flags, seasons: flags.seasons.map((s) => (s.id === season ? { ...s, monitored: body!.monitored } : s)) }
        return json(200, flags.seasons.find((s) => s.id === season))
      }
      flags = { ...flags, episodes: flags.episodes.map((e) => (e.id === episode ? { ...e, monitored: body!.monitored } : e)) }
      return json(200, flags.episodes.find((e) => e.id === episode))
    }
    if (path === '/api/v1/admin/files/delete' && method === 'POST') {
      const { ids } = body as unknown as { ids: string[] }
      return json(200, { deleted: ids, missing: [], failed: [] })
    }
    if (path === '/api/v1/admin/episodes/monitored' && method === 'PUT') {
      if (fail) return json(500, { error: { code: 'internal', message: 'boom' } })
      const { ids, monitored } = body as unknown as { ids: string[]; monitored: boolean }
      flags = { ...flags, episodes: flags.episodes.map((e) => (ids.includes(e.id) ? { ...e, monitored } : e)) }
      return json(200, { updated: ids.length })
    }
    return json(404, { error: { code: 'not_found', message: 'no' } })
  }))
  return { calls, addRows: () => { hasRows = true }, patches: () => calls.filter((c) => c.method === 'PATCH'), gets: () => calls.filter((c) => c.path === '/api/v1/admin/series/s1/monitoring') }
}


test('without acquisition a series page lists only the seasons and episodes that the server holds', async () => {
  signedInAs(false)
  vi.mocked(loadSeriesEpisodes).mockResolvedValue({
    seasons: [
      { number: 1, title: 'Season 1', episode_count: 4, available_count: 2 },
      { number: 2, title: 'Season 2', episode_count: 8, available_count: 0 },
    ],
    items: [
      ...guide.items.filter((e) => e.season_number === 1),
      { id: 'e9', series_id: 's1', season_number: 1, number: 9, title: 'Lost', availability: 'missing', files: [] },
      { series_id: 's1', season_number: 1, number: 10, title: 'Later', air_date: '2099-01-01', availability: 'unaired', files: [] },
      { series_id: 's1', season_number: 2, number: 1, title: 'Return', availability: 'missing', files: [] },
    ],
  } as never)
  const held = { ...series, series: { ...(series as { series: object }).series, seasons: [{ id: 'se1', number: 1, available_count: 2 }, { id: 'se2', number: 2, available_count: 0 }] } } as unknown as LoadedTitle
  mount(held, null, undefined, { acquisition: false })
  expect(await screen.findByRole('button', { name: 'Play Second' })).toBeInTheDocument()
  expect(screen.getByText('2 episodes')).toBeInTheDocument()
  expect(screen.getByText('1 season')).toBeInTheDocument()
  for (const name of ['Lost', 'Later', 'Not downloaded', 'Season 2']) expect(screen.queryByText(name)).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Season 1', pressed: true }))
  const panel = await screen.findByRole('dialog', { name: 'Ashfall · Season 1' })
  expect(panel).toHaveTextContent('2 episodes')
  expect(panel).not.toHaveTextContent(/downloaded/)
})


test('without acquisition a title has no search and no monitoring, and moss is asked for nothing about its downloads', async () => {
  const server = monitoringServer()
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  mount(movie, null, undefined, { acquisition: false })
  await waitFor(() => expect(server.calls.some((c) => c.path.endsWith('/auth/me'))).toBe(true))
  let menu = await openDesktopMore()
  await waitFor(() => expect(itemLabels(menu).slice(0, 5)).toEqual(['Get Info', 'Manage Files', 'History', 'Edit', 'Delete']))
  for (const name of ['Search Movie', 'Manual Search', 'Monitoring']) expect(itemLabels(menu)).not.toContain(name)
  expect(menu.firstElementChild).not.toHaveAttribute('role', 'separator')
  cleanup()
  mount(twoSeasons, null, undefined, { acquisition: false })
  await screen.findByRole('button', { name: 'Play Pilot' })
  menu = await openDesktopMore()
  await waitFor(() => expect(itemLabels(menu)).toEqual(['Get Info', 'Manage Episodes', 'History', 'Intro/Credits', 'Edit', 'Delete', 'Report a problem']))
  // Without acquisition Report a problem is the series' one general item: no divider starts or ends the menu.
  expect(menu.firstElementChild).not.toHaveAttribute('role', 'separator')
  expect(menu.lastElementChild).not.toHaveAttribute('role', 'separator')
  expect(document.querySelector('.is-unmonitored')).toBeNull()
  expect(server.calls.map((c) => c.path).filter((path) => /acquisition|monitoring|wanted/.test(path))).toEqual([])
})

/* ---- the title actions in the phone's More menu ---- */

const openMore = async () => {
  fireEvent.click(within(screen.getByRole('group', { name: 'Title actions' })).getByRole('button', { name: 'More' }))
  return screen.findByRole('menu', { name: 'More actions' })
}
const menuLabels = (menu: HTMLElement) => within(menu).getAllByRole('menuitem').map((item) => item.textContent?.trim())

test('phone: a film gets the film actions in More', async () => {
  phoneWidth()
  signedInAs(true)
  mount(movie, null)
  await waitFor(() => expect(fetch).toHaveBeenCalled())
  const menu = await openMore()
  await waitFor(() => expect(menuLabels(menu).slice(0, 8)).toEqual(['Get Info', 'Search Movie', 'Manual Search', 'Manage Files', 'History', 'Monitoring', 'Edit', 'Delete']))
  // One way to delete a film, and nothing about episodes.
  expect(menuLabels(menu).filter((label) => /delete/i.test(label ?? ''))).toEqual(['Delete'])
  expect(menu).not.toHaveTextContent(/episode/i)
  fireEvent.click(within(menu).getByRole('menuitem', { name: 'Search Movie' }))
  expect(await screen.findByRole('alertdialog', { name: 'Search Movie' })).toHaveTextContent('Search for this movie?')
})

/* ---- Download: moss signs a link to the file, and an anchor click saves it ---- */

/** moss for the download tests: POST /files/{id}/download answers a link, or 404 with `fail`. Returns the paths posted. */
function downloadServer({ fail = false } = {}) {
  const posts: string[] = []
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0]!
    if (init?.method === 'POST' && path.startsWith('/api/v1/files/')) {
      posts.push(path)
      return fail
        ? new Response(JSON.stringify({ error: { code: 'not_found', message: 'The file is gone.' } }), { status: 404 })
        : new Response(JSON.stringify({ url: '/video/tok/original/Dune.mkv', file_name: 'Dune (2021).mkv', size: 42 }), { status: 200 })
    }
    return new Response(JSON.stringify({ error: { code: 'not_found', message: 'no' } }), { status: 404 })
  }))
  const clicks: { href: string | null; download: string }[] = []
  const click = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (this: HTMLAnchorElement) { clicks.push({ href: this.getAttribute('href'), download: this.download }) })
  onTestFinished(() => click.mockRestore())
  return { posts, clicks }
}

test("download: an episode row's menu saves that episode's file", async () => {
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  const { posts, clicks } = downloadServer()
  mount(twoSeasons, null)
  fireEvent.click(await screen.findByRole('button', { name: 'Actions for Pilot' }))
  fireEvent.click(await screen.findByRole('menuitem', { name: 'Download' }))
  await waitFor(() => expect(clicks).toHaveLength(1))
  expect(posts).toEqual(['/api/v1/files/fe1/download'])
})

test("an administrator opens Intro and credits from an episode's menu; a viewer has no such entry", async () => {
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  signedInAs(true)
  mount(twoSeasons, null)
  fireEvent.click(await screen.findByRole('button', { name: 'Actions for Pilot' }))
  fireEvent.click(await screen.findByRole('menuitem', { name: 'Intro/Credits' }))
  const dialog = await screen.findByRole('dialog', { name: 'Intro/Credits' })
  expect(within(dialog).getByRole('button', { name: 'Check this episode' })).toBeInTheDocument()
  expect(within(dialog).getByText('Ashfall · S1 · E1 · Pilot')).toBeInTheDocument()
  cleanup()
  signedInAs(false)
  mount(twoSeasons, null)
  fireEvent.click(await screen.findByRole('button', { name: 'Actions for Pilot' }))
  expect(await screen.findByRole('menuitem', { name: 'Download' })).toBeInTheDocument()
  expect(screen.queryByRole('menuitem', { name: 'Intro/Credits' })).toBeNull()
})

test("an administrator's episode menu ends with Delete, which asks first and then deletes the episode's file", async () => {
  const moss = monitoringServer()
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  mount(twoSeasons, null)
  fireEvent.click(await screen.findByRole('button', { name: 'Actions for Pilot' }))
  const menu = await screen.findByRole('menu', { name: 'Actions for Pilot' })
  await waitFor(() => expect(itemLabels(menu).at(-1)).toBe('Delete'))
  // No entry ends in an ellipsis.
  expect(itemLabels(menu).filter((label) => label?.endsWith('…'))).toEqual([])
  fireEvent.click(within(menu).getByRole('menuitem', { name: 'Delete' }))
  const confirm = await screen.findByRole('alertdialog', { name: 'Delete S1 · E1 · Pilot?' })
  expect(moss.calls.some((c) => c.path === '/api/v1/admin/files/delete')).toBe(false)
  fireEvent.click(within(confirm).getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(screen.queryByRole('alertdialog', { name: 'Delete S1 · E1 · Pilot?' })).toBeNull())
  expect(moss.calls.filter((c) => c.path === '/api/v1/admin/files/delete')).toEqual([{ method: 'POST', path: '/api/v1/admin/files/delete', body: { ids: ['fe1'], unmonitor: true } }])
})

test('table: Monitored shows a filled bookmark or a crossed one, a left-out row is greyed out, and a click on Intro/Credits opens that dialog', async () => {
  monitoringServer()
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  mount(twoSeasons, null)
  const table = await openTable()
  expect(await within(table).findByRole('columnheader', { name: 'Monitored' })).toBeInTheDocument()
  const pilot = within(table).getByRole('row', { name: /Pilot/ })
  const second = within(table).getByRole('row', { name: /Second/ })
  expect(await within(pilot).findByRole('button', { name: 'Monitor Pilot', pressed: true })).toBeInTheDocument()
  expect(within(second).getByRole('button', { name: 'Monitor Second', pressed: false })).toBeInTheDocument()
  // Search leaves Second out: its row is greyed out.
  expect(second).toHaveClass('is-unmonitored')
  expect(pilot).not.toHaveClass('is-unmonitored')
  const cell = await within(pilot).findByRole('button', { name: 'Intro/Credits for Pilot: Intro: 1:32 to 3:02. Credits: none, set by hand' })
  expect(cell).toHaveTextContent('Intro')
  fireEvent.click(cell)
  expect(await screen.findByRole('dialog', { name: 'Intro/Credits' })).toBeInTheDocument()
  expect(pilot).toHaveAttribute('aria-selected', 'false') // the click opens the dialog and does not mark the row
})

test('table: a click on the bookmark turns the episode over, and on in a season that is off turns the season on', async () => {
  const moss = monitoringServer()
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  mount(twoSeasons, null)
  const table = await openTable()
  const pilot = await within(table).findByRole('button', { name: 'Monitor Pilot', pressed: true })
  // Search sits beside a filled bookmark, and is gone (inert, faded out) beside a crossed one.
  expect(within(table).getByRole('button', { name: 'Search for Pilot' })).toHaveAttribute('data-shown')
  expect(within(table).getByRole('button', { name: 'Search for Second' })).toHaveAttribute('inert')
  fireEvent.click(pilot)
  await waitFor(() => expect(within(table).getByRole('button', { name: 'Monitor Pilot' })).toHaveAttribute('aria-pressed', 'false'))
  expect(within(table).getByRole('row', { name: /Pilot/ })).toHaveAttribute('aria-selected', 'false')
  expect(within(table).getByRole('button', { name: 'Search for Pilot' })).toHaveAttribute('inert')
  expect(within(table).getByRole('button', { name: 'Search for Pilot' })).not.toHaveAttribute('data-shown')
  // The step under the table goes to the next season.
  fireEvent.click(within(screen.getByRole('navigation', { name: 'Seasons' })).getByRole('button', { name: 'Season 2' }))
  fireEvent.click(await within(await screen.findByRole('table')).findByRole('button', { name: 'Monitor Return', pressed: false }))
  await waitFor(() => expect(screen.getByRole('button', { name: 'Monitor Return' })).toHaveAttribute('aria-pressed', 'true'))
  expect(moss.calls.filter((c) => c.method !== 'GET')).toEqual([
    { method: 'PUT', path: '/api/v1/admin/episodes/monitored', body: { ids: ['e1'], monitored: false } },
    { method: 'PATCH', path: '/api/v1/admin/seasons/se2', body: { monitored: true } },
    { method: 'PUT', path: '/api/v1/admin/episodes/monitored', body: { ids: ['e3'], monitored: true } },
  ])
})

test('table: a series just requested has no bookmarks until its rows are in the library, then shows the seasons that were not picked as off', async () => {
  const moss = monitoringServer({ rows: false })
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  const client = acquisitionClient(noRetry)
  const refresher = new StreamRefresher(client, ['library'])
  onTestFinished(() => refresher.stop())
  mount(twoSeasons, null, undefined, { client })
  await openTable()
  await waitFor(() => expect(moss.gets().length).toBeGreaterThan(0))
  fireEvent.click(within(screen.getByRole('navigation', { name: 'Seasons' })).getByRole('button', { name: 'Season 2' }))
  await screen.findByRole('row', { name: /Return/ })
  // The guide lists the episode, but moss has no flag for it to show or to change.
  expect(screen.queryByRole('button', { name: 'Monitor Return' })).toBeNull()
  moss.addRows()
  act(() => refresher.change('library', ['l1']))
  fireEvent.click(await screen.findByRole('button', { name: 'Monitor Return', pressed: false }))
  await waitFor(() => expect(screen.getByRole('button', { name: 'Monitor Return' })).toHaveAttribute('aria-pressed', 'true'))
  expect(moss.calls.filter((c) => c.method === 'PUT')).toEqual([
    { method: 'PUT', path: '/api/v1/admin/episodes/monitored', body: { ids: ['e3'], monitored: true } },
  ])
})

test('table: the strip of marked episodes turns their monitoring on, then off', async () => {
  const moss = monitoringServer()
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  mount(twoSeasons, null)
  const table = await openTable()
  await within(table).findByRole('button', { name: 'Monitor Pilot', pressed: true })
  fireEvent.click(within(table).getByRole('checkbox', { name: 'Select all episodes' }))
  const bar = await screen.findByRole('toolbar', { name: 'Actions for the selected episodes' })
  // Second is left out of search, so the strip offers Monitor.
  fireEvent.click(within(bar).getByRole('button', { name: 'Monitor' }))
  await waitFor(() => expect(within(table).getByRole('button', { name: 'Monitor Second' })).toHaveAttribute('aria-pressed', 'true'))
  fireEvent.click(await within(bar).findByRole('button', { name: 'Unmonitor' }))
  await waitFor(() => expect(within(table).getByRole('button', { name: 'Monitor Pilot' })).toHaveAttribute('aria-pressed', 'false'))
  expect(moss.calls.filter((c) => c.method !== 'GET')).toEqual([
    { method: 'PUT', path: '/api/v1/admin/episodes/monitored', body: { ids: ['e1', 'e2'], monitored: true } },
    { method: 'PUT', path: '/api/v1/admin/episodes/monitored', body: { ids: ['e1', 'e2'], monitored: false } },
  ])
})

test('table: with the series not monitored there is no Monitored column and no row is greyed out', async () => {
  monitoringServer({ series: false })
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  mount(twoSeasons, null)
  const table = await openTable()
  await within(table).findByRole('button', { name: /^Intro\/Credits for Pilot/ })
  expect(within(table).queryByRole('columnheader', { name: 'Monitored' })).toBeNull()
  expect(within(table).queryByRole('button', { name: /^Monitor / })).toBeNull()
  // Nothing says why, so no row is greyed out.
  expect(table.querySelectorAll('.is-unmonitored')).toHaveLength(0)
})

test('wide: a click on an episode brings the chips and the list to its resting place; a focus does not', async () => {
  const scrolled: Element[] = []
  Element.prototype.scrollIntoView = function () { scrolled.push(this) }
  onTestFinished(() => { delete (Element.prototype as Partial<Element>).scrollIntoView })
  const episode = (n: number) => ({ id: `e${n}`, series_id: 's1', season_number: 1, number: n, title: `Part ${n}`, availability: 'available', playable: true, files: [] })
  vi.mocked(loadSeriesEpisodes).mockResolvedValue({ seasons: [{ number: 1, title: 'Season 1', episode_count: 3, available_count: 3 }], items: [1, 2, 3].map(episode) } as never)
  mount(series, null)
  const title = await screen.findByRole('button', { name: 'Part 3' })
  const list = title.closest<HTMLElement>('.td-scroll')!
  // The clicked row rests with the two episodes before it showing: the first row is the one at the top.
  const twoAbove = list.querySelector<HTMLElement>('[data-ep="e1"]')!
  // jsdom has no layout. The row moves up while the rows above it settle.
  let top = 400
  Object.defineProperty(twoAbove, 'offsetTop', { get: () => top })
  Object.defineProperty(list, 'scrollHeight', { value: 1000 })
  Object.defineProperty(list, 'clientHeight', { value: 300 })

  act(() => title.focus())
  await act(() => new Promise((done) => setTimeout(done, 100)))
  expect(list.scrollTop).toBe(0)
  expect(scrolled).toEqual([])

  // A mouse click on another row presses first, then focuses, then clicks.
  const other = list.querySelector<HTMLElement>('[data-ep="e1"] .td-pick')!
  act(() => other.focus())
  scrolled.length = 0
  act(() => title.blur())
  fireEvent.mouseDown(title)
  act(() => title.focus())
  fireEvent.click(title)
  expect(scrolled).toEqual([document.querySelector('.td-lhead')])
  await waitFor(() => expect(list.scrollTop).toBeGreaterThan(50))
  top = 100
  // The first row rests 12px below the top of the list.
  await waitFor(() => expect(Math.abs(list.scrollTop - 88)).toBeLessThan(1), { timeout: 2000 })
})

const threeEpisodes = () => {
  const episode = (n: number) => ({ id: `e${n}`, series_id: 's1', season_number: 1, number: n, title: `Part ${n}`, availability: 'available', playable: true, files: [] })
  vi.mocked(loadSeriesEpisodes).mockResolvedValue({ seasons: [{ number: 1, title: 'Season 1', episode_count: 4, available_count: 4 }], items: [1, 2, 3, 4].map(episode) } as never)
}
/** A mouse click: the press, the focus, then the click. */
const clickRow = (button: HTMLElement, mods: { shiftKey?: boolean; metaKey?: boolean } = {}) => {
  fireEvent.mouseDown(button, mods)
  act(() => button.focus())
  fireEvent.click(button, mods)
}

test('wide: a click on the open episode closes it again', async () => {
  threeEpisodes()
  mount(series, null)
  const title = await screen.findByRole('button', { name: 'Part 3' })
  clickRow(title)
  expect(title).toHaveAttribute('aria-expanded', 'true')
  act(() => title.blur())
  clickRow(title)
  expect(title).toHaveAttribute('aria-expanded', 'false')
  act(() => title.blur())
  clickRow(title)
  expect(title).toHaveAttribute('aria-expanded', 'true')
})

test('wide: cmd and shift clicks mark episodes, the strip counts them and Escape clears them', async () => {
  threeEpisodes()
  mount(series, null)
  const part = async (n: number) => screen.findByRole('button', { name: `Part ${n}` })
  clickRow(await part(2))
  clickRow(await part(4), { metaKey: true })
  const bar = await screen.findByRole('toolbar', { name: 'Actions for the selected episodes' })
  expect(within(bar).getByRole('status')).toHaveTextContent('2 selected')
  expect(within(bar).getByRole('button', { name: 'Set Watched' })).toBeInTheDocument()
  expect(document.querySelectorAll('.td-ep.is-marked')).toHaveLength(2)
  expect((await part(2)).getAttribute('aria-expanded')).toBe('false')
  clickRow(await part(1), { shiftKey: true })
  expect(within(bar).getByRole('status')).toHaveTextContent('4 selected')
  // The list keeps the key, so the page does not also go Back.
  expect(fireEvent.keyDown(document.body, { key: 'Escape' })).toBe(false)
  await waitFor(() => expect(screen.queryByRole('toolbar', { name: 'Actions for the selected episodes' })).toBeNull())
  expect(document.querySelectorAll('.td-ep.is-marked')).toHaveLength(0)
})

test('wide: the table view lists the episodes with check boxes that mark them, and the choice is not kept', async () => {
  signedInAs(true)
  threeEpisodes()
  mount(series, null)
  await screen.findByRole('button', { name: 'Part 3' })
  fireEvent.click(await screen.findByRole('radio', { name: 'Table' }))
  const table = await screen.findByRole('table')
  expect(within(table).getAllByRole('row')).toHaveLength(5)
  fireEvent.click(within(table).getByRole('checkbox', { name: 'Select Part 2' }))
  fireEvent.click(within(table).getByRole('checkbox', { name: 'Select Part 4' }), { shiftKey: true })
  const bar = await screen.findByRole('toolbar', { name: 'Actions for the selected episodes' })
  expect(within(bar).getByRole('status')).toHaveTextContent('3 selected')
  fireEvent.click(within(table).getByRole('checkbox', { name: 'Select all episodes' }))
  await waitFor(() => expect(within(bar).getByRole('status')).toHaveTextContent('4 selected'))
  // The table has no Play button: the row's menu starts with Play, and Play from beginning is left out of an unstarted episode.
  fireEvent.click(within(table).getByRole('button', { name: 'Actions for Part 2' }))
  const menu = await screen.findByRole('menu', { name: 'Actions for Part 2' })
  expect(itemLabels(menu)[0]).toBe('Play')
  expect(itemLabels(menu)).not.toContain('Play from beginning')
  // The switch is for this visit only: the page opens again with the list.
  cleanup()
  mount(series, null)
  await screen.findByRole('button', { name: 'Part 3' })
  expect(screen.queryByRole('table')).toBeNull()
  expect(screen.getByRole('radio', { name: 'List' })).toBeChecked()
})

test('wide: the list is the default and the episode in the address is selected in it, whatever view was kept before', async () => {
  signedInAs(true)
  onTestFinished(() => localStorage.removeItem('kow.episodes.view'))
  // A table choice that an earlier version kept for every title.
  localStorage.setItem('kow.episodes.view', '"table"')
  vi.mocked(loadEpisode).mockResolvedValueOnce({ id: 'e2', series_id: 's1', season_id: 'se1', number: 2, title: 'Part 2' } as never)
  threeEpisodes()
  mount(series, null, vi.fn(), { startCollapsed: true, path: '/?episode=e2' })
  await screen.findByRole('button', { name: 'Part 3' })
  expect(screen.queryByRole('table')).toBeNull()
  await waitFor(() => expect(document.querySelector('[data-ep="e2"]')).toHaveClass('is-sel'))
})

test('wide: a click on the title of any episode opens its details and selects the row; with cmd it marks the row', async () => {
  threeEpisodes()
  mount(series, null)
  await screen.findByRole('button', { name: 'Part 3' })
  const row = (n: number) => document.querySelector<HTMLElement>(`[data-ep="e${n}"]`)!
  const title = (n: number) => row(n).querySelector('.td-title')!
  // The press does not focus the row: the list would move under the pointer before the release.
  expect(fireEvent.mouseDown(title(3))).toBe(false)
  fireEvent.click(title(3))
  expect(await screen.findByRole('dialog', { name: /Part 3/ })).toBeInTheDocument()
  expect(row(3)).toHaveClass('is-sel')
  fireEvent.keyDown(document.activeElement!, { key: 'Escape' })
  expect(fireEvent.mouseDown(title(2), { metaKey: true })).toBe(true)
  fireEvent.click(title(2), { metaKey: true })
  expect(row(2)).toHaveClass('is-marked')
  expect(screen.queryByRole('dialog', { name: /Part 2/ })).toBeNull()
})

test('wide: in the table view a click on the title opens the details and does not mark the row; with shift or cmd it marks', async () => {
  signedInAs(true)
  threeEpisodes()
  mount(series, null)
  const table = await openTable()
  const title = (n: number) => within(table).getByRole('button', { name: `Part ${n}` })
  fireEvent.click(title(2))
  expect(await screen.findByRole('dialog', { name: /Part 2/ })).toBeInTheDocument()
  expect(title(2).closest('tr')).not.toHaveClass('is-marked')
  fireEvent.click(title(3), { metaKey: true })
  fireEvent.click(title(4), { shiftKey: true })
  expect(title(3).closest('tr')).toHaveClass('is-marked')
  expect(title(4).closest('tr')).toHaveClass('is-marked')
})

test('wide: in the table view a click on a row marks it, and a double click opens the details and leaves the marks as they were', async () => {
  signedInAs(true)
  onTestFinished(() => localStorage.removeItem('kow.episodes.view'))
  threeEpisodes()
  mount(series, null)
  await screen.findByRole('button', { name: 'Part 3' })
  fireEvent.click(await screen.findByRole('radio', { name: 'Table' }))
  const table = await screen.findByRole('table')
  const row = (n: number) => within(table).getByRole('checkbox', { name: `Select Part ${n}` }).closest('tr')!
  fireEvent.click(row(2).querySelector('.td-tc-title')!)
  expect(row(2)).toHaveClass('is-marked')
  // A double click is click, click, dblclick: part 4 ends unmarked, part 2 stays marked.
  const four = row(4).querySelector('.td-tc-title')!
  fireEvent.click(four)
  fireEvent.click(four)
  fireEvent.doubleClick(four)
  expect(row(4)).not.toHaveClass('is-marked')
  expect(row(2)).toHaveClass('is-marked')
  expect(await screen.findByRole('dialog', { name: /Part 4/ })).toBeInTheDocument()
  // The row's menu button does not mark the row.
  fireEvent.click(within(table).getByRole('button', { name: 'Actions for Part 3' }))
  expect(row(3)).not.toHaveClass('is-marked')
})

test('wide: a wheel over the episodes moves the page first after each change of view', async () => {
  signedInAs(true)
  const page = document.documentElement
  const scrollBy = vi.fn()
  // A page with 500px left to scroll.
  Object.defineProperty(page, 'scrollHeight', { configurable: true, value: 1500 })
  Object.defineProperty(page, 'clientHeight', { configurable: true, value: 1000 })
  Object.defineProperty(page, 'scrollBy', { configurable: true, value: scrollBy })
  onTestFinished(() => { for (const name of ['scrollHeight', 'clientHeight', 'scrollBy']) Reflect.deleteProperty(page, name) })
  threeEpisodes()
  mount(series, null)
  await screen.findByRole('button', { name: 'Part 3' })
  const wheelMovesPage = () => {
    scrollBy.mockClear()
    // fireEvent answers false when the event's default (the browser scrolls the list) was prevented.
    expect(fireEvent.wheel(document.querySelector('.td-scroll')!, { deltaY: 100 })).toBe(false)
    expect(scrollBy).toHaveBeenCalledWith({ top: 100, behavior: 'instant' })
  }
  wheelMovesPage()
  fireEvent.click(await screen.findByRole('radio', { name: 'Table' }))
  await screen.findByRole('table')
  wheelMovesPage()
  fireEvent.click(screen.getByRole('radio', { name: 'List' }))
  await waitFor(() => expect(screen.queryByRole('table')).toBeNull())
  wheelMovesPage()
})

test('wide: the table view is an administrator\'s: a viewer gets no switch and the list, whatever was kept before', async () => {
  signedInAs(false)
  onTestFinished(() => localStorage.removeItem('kow.episodes.view'))
  localStorage.setItem('kow.episodes.view', '"table"')
  threeEpisodes()
  mount(series, null)
  await screen.findByRole('button', { name: 'Part 3' })
  expect(screen.queryByRole('radio', { name: 'Table' })).toBeNull()
  expect(screen.queryByRole('table')).toBeNull()
})

test('wide: the collapsed header shows clear art beside the facts and falls back to the title on error', async () => {
  const withLogo = {
    kind: 'series',
    series: { ...(series as { series: object }).series, logo_url: '/api/v1/images/s1-logo.png' },
  } as unknown as LoadedTitle
  mount(withLogo, null, vi.fn(), { startCollapsed: true })
  const header = document.querySelector<HTMLElement>('.td-hero-summary')!
  const img = within(header).getByRole('img', { name: 'Ashfall' })
  expect(img).toHaveAttribute('src', expect.stringContaining('/api/v1/images/s1-logo.png'))
  expect(await within(header).findByText('Films')).toBeInTheDocument()
  expect(within(header).getByText('2024')).toBeInTheDocument()
  expect(within(header).getByText('1 season')).toBeInTheDocument()

  fireEvent.error(img)
  expect(within(header).queryByRole('img', { name: 'Ashfall' })).toBeNull()
  expect(within(header).getByRole('heading', { name: 'Ashfall', level: 1 })).toHaveTextContent('Ashfall')
})

test("the other titles of a film's library show their posters, in Home's poster frame; one without a poster shows its name", async () => {
  vi.mocked(loadMore).mockResolvedValueOnce([
    { id: 'm2', title: 'Heat', year: 1995, kind: 'movie', poster: '/api/v1/images/m2.jpg', badges: {} },
    { id: 'm3', title: 'Ran', year: 1985, kind: 'movie', badges: {} },
  ])
  mount(movie, null)
  const more = await screen.findByRole('region', { name: 'More from the library' })
  const [heat, ran] = [...more.querySelectorAll<HTMLElement>('.poster-art')]
  expect(heat!.style.background).toContain('/api/v1/images/m2.jpg')
  expect(heat).toBeEmptyDOMElement()
  expect(ran).toHaveTextContent('Ran')
})

/* ---- a film with two audio tracks in one language ---- */

const twoEnglish = { kind: 'movie', movie: { ...(movie as Extract<LoadedTitle, { kind: 'movie' }>).movie, files: [{ id: 'f1', playable: true, tracks: [
  { type: 'video', number: 1, codec: 'h264', width: 1920, height: 1080 },
  { type: 'audio', number: 1, codec: 'eac3', channels: 6, language: 'en', default: true },
  { type: 'audio', number: 2, codec: 'ac3', channels: 2, language: 'en', default: false },
] }] } } as unknown as LoadedTitle

/** moss's preference store for the film's choices: GET answers what the last PUT saved. Returns the saved documents. */
function preferenceServer() {
  const saved: Record<string, unknown>[] = []
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    if (String(url).includes('/me/preferences/item-subtitle-m1')) {
      if (init?.method === 'PUT') saved.push(JSON.parse(String(init.body)).value)
      const value = saved.at(-1)
      if (value) return new Response(JSON.stringify({ value, updated_at: '2026-01-01T00:00:00Z' }), { status: 200 })
    }
    return new Response(JSON.stringify({ error: { code: 'not_found', message: 'no' } }), { status: 404 })
  }))
  return saved
}
const checks = (menu: HTMLElement) => within(menu).getAllByRole('menuitemradio').map((item) => [item.textContent?.trim(), item.getAttribute('aria-checked')])

test('phone: two English tracks are two rows; the default is ticked, and a pick ticks only that track and saves it with its file', async () => {
  phoneWidth()
  const saved = preferenceServer()
  mount(twoEnglish, null)
  const open = async () => {
    fireEvent.click(within(screen.getByRole('group', { name: 'Title actions' })).getByRole('button', { name: /^Audio/ }))
    return screen.findByRole('menu', { name: 'Audio' })
  }
  let menu = await open()
  await waitFor(() => expect(checks(menu)).toEqual([['English · E-AC-3 5.1', 'true'], ['English · AC-3 2.0', 'false']]))
  fireEvent.click(within(menu).getByRole('menuitemradio', { name: 'English · AC-3 2.0' }))
  await waitFor(() => expect(saved.at(-1)).toMatchObject({ version: 1, audioTrack: 2, audioFileId: 'f1', audioLanguage: 'en' }))
  menu = await open()
  expect(checks(menu)).toEqual([['English · E-AC-3 5.1', 'false'], ['English · AC-3 2.0', 'true']])
})

test('desktop: the Audio selector lists both English tracks and ticks only the saved one', async () => {
  const saved = preferenceServer()
  saved.push({ version: 1, audioLanguage: 'en', audioTrack: 2, audioFileId: 'f1' })
  mount(twoEnglish, null)
  const button = await screen.findByRole('button', { name: /Audio/ })
  await waitFor(() => expect(button).toHaveTextContent('English AC-3 2.0'))
  fireEvent.click(button)
  const menu = await screen.findByRole('menu')
  expect(checks(menu)).toEqual([['English · E-AC-3 5.1', 'false'], ['English · AC-3 2.0', 'true']])
})

/* ---- a film with two files ---- */

const twoFiles = { kind: 'movie', movie: { ...(movie as Extract<LoadedTitle, { kind: 'movie' }>).movie, files: [
  { id: 'f1', playable: true, tracks: [
    { type: 'video', number: 1, codec: 'h264', width: 1920, height: 1080 },
    { type: 'audio', number: 2, codec: 'aac', channels: 2, language: 'en', default: true },
  ] },
  { id: 'f2', playable: true, tracks: [
    { type: 'video', number: 1, codec: 'hevc', width: 3840, height: 2160 },
    { type: 'audio', number: 2, codec: 'eac3', channels: 6, language: 'en', default: true },
    { type: 'audio', number: 3, codec: 'ac3', channels: 2, language: 'ja', default: false },
    { type: 'subtitle', number: 4, codec: 'subrip', language: 'es' },
  ] },
] } } as unknown as LoadedTitle

test('desktop: Play sends the file picked in Video, with the audio and subtitle tracks the page shows for it', async () => {
  const saved = preferenceServer()
  saved.push({ version: 1, audioLanguage: 'ja', audioTrack: 3, audioFileId: 'f2' })
  const play = vi.fn<PlayFn>()
  mount(twoFiles, null, play)
  fireEvent.click(await screen.findByRole('button', { name: /Video/ }))
  fireEvent.click(within(await screen.findByRole('menu')).getByRole('menuitemradio', { name: /4K/ }))
  fireEvent.click(await screen.findByRole('button', { name: /Subtitles/ }))
  fireEvent.click(within(await screen.findByRole('menu')).getByRole('menuitemradio', { name: /Spanish/ }))
  await waitFor(() => expect(screen.getByRole('button', { name: /Audio/ })).toHaveTextContent('Japanese'))
  fireEvent.click(screen.getByRole('button', { name: /^Play/ }))
  expect(play).toHaveBeenCalledWith(expect.objectContaining({ id: 'm1', fileId: 'f2', audio: { track: 3, fileId: 'f2' }, subtitle: { track: 4, fileId: 'f2' } }))
})

test('desktop: without a Video pick, Play names no file, and moss picks it', async () => {
  preferenceServer()
  const play = vi.fn<PlayFn>()
  mount(twoFiles, null, play)
  await screen.findByRole('button', { name: /Video/ })
  fireEvent.click(screen.getByRole('button', { name: /^Play/ }))
  expect(play.mock.lastCall?.[0].fileId).toBeUndefined()
  expect(play.mock.lastCall?.[0].subtitle).toBeUndefined()
})

test('wide: a season with a long name of its own has its number on the chip, and its name in its details', async () => {
  const name = 'Rascal Does Not Dream of Santa Claus'
  vi.mocked(loadSeriesEpisodes).mockResolvedValue({ ...guide, seasons: guide.seasons.map((s) => (s.number === 2 ? { ...s, title: name } : s)) } as never)
  mount(twoSeasons, null)
  const chip = await screen.findByRole('button', { name: 'Season 2', pressed: false })
  expect(screen.queryByText(name)).toBeNull()
  fireEvent.click(chip)
  fireEvent.click(await screen.findByRole('button', { name: 'Season 2', pressed: true }))
  const panel = await screen.findByRole('dialog', { name: `Ashfall · ${name}` })
  expect(within(panel).getByRole('heading', { name })).toBeInTheDocument()
  expect(within(panel).getByText('Ashfall · Season 2')).toBeInTheDocument()
})

/* ---- the calendar ---- */

/** A moss whose calendar holds the series in `mine`. Any other request is not found, as in the other tests. */
function calendarMoss(mine: string[]) {
  const sent: string[] = []
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url)
    const one = /\/me\/calendar\/series\/([^?]+)$/.exec(path)?.[1]
    if (one) {
      sent.push(`${init?.method} ${one}`)
      mine = init?.method === 'PUT' ? [...mine, one] : mine.filter((id) => id !== one)
      return new Response(null, { status: 204 })
    }
    if (path.includes('/me/calendar/series')) return new Response(JSON.stringify({ items: mine.map((id) => ({ id, title: 'Ashfall', library_id: 'l1', next_episode: null })) }), { status: 200 })
    return new Response(JSON.stringify({ error: { code: 'not_found', message: 'no' } }), { status: 404 })
  }))
  return sent
}

test('a series goes into the calendar and out of it from its page, and from its More menu', async () => {
  const sent = calendarMoss([])
  mount(series, null)
  const add = await screen.findByRole('button', { name: 'Add to calendar' })
  expect(add).toHaveAttribute('aria-pressed', 'false')
  fireEvent.click(add)
  expect(await screen.findByRole('button', { name: 'Remove from calendar' })).toHaveAttribute('aria-pressed', 'true')
  expect(await screen.findByText('Ashfall is in your calendar.')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'View calendar' })).toBeInTheDocument()
  const menu = await openDesktopMore()
  fireEvent.click(within(menu).getByRole('menuitem', { name: 'Remove from calendar' }))
  expect(await screen.findByRole('button', { name: 'Add to calendar' })).toBeInTheDocument()
  expect(sent).toEqual(['PUT s1', 'DELETE s1'])
})

test('phone: the calendar is one of the labelled actions of a series', async () => {
  phoneWidth()
  calendarMoss(['s1'])
  mount(series, null)
  const actions = await screen.findByRole('group', { name: 'Title actions' })
  expect(await within(actions).findByRole('button', { name: 'Remove from calendar' })).toHaveTextContent('Calendar')
})

test('a movie has no calendar button, and no title has one while the calendar is off', async () => {
  calendarMoss([])
  mount(movie, null)
  expect(await screen.findByRole('button', { name: 'More actions' })).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: /calendar/ })).toBeNull()
  cleanup()
  localStorage.setItem('kow.calendar.enabled', 'false')
  mount(series, null)
  const menu = await openDesktopMore()
  expect(within(menu).queryByRole('menuitem', { name: /calendar/ })).toBeNull()
  expect(screen.queryByRole('button', { name: /calendar/ })).toBeNull()
  expect(vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes('/me/calendar'))).toEqual([])
  localStorage.removeItem('kow.calendar.enabled')
})

test('a link to an episode that has not aired opens its season at it', async () => {
  vi.mocked(loadSeriesEpisodes).mockResolvedValueOnce({
    seasons: [{ number: 1, title: 'Season 1', episode_count: 2, available_count: 1 }],
    items: [
      { id: 'e1', series_id: 's1', season_number: 1, number: 1, title: 'Pilot', availability: 'available', playable: true, files: [] },
      { id: 'e2', series_id: 's1', season_number: 1, number: 2, title: 'Later', air_date: '2999-01-01', availability: 'unaired', playable: false, files: [] },
    ],
  } as never)
  vi.mocked(loadEpisode).mockResolvedValueOnce({ id: 'e2', season_id: 'se1', number: 2, title: 'Later' } as never)
  mount(series, null, vi.fn(), { startCollapsed: true, path: '/?episode=e2' })
  await waitFor(() => expect(document.querySelector('[data-ep="1-2"]')).toHaveClass('is-sel'))
  expect(document.querySelector('[data-ep="e1"]')).not.toHaveClass('is-sel')
})

test.each([['phone', true], ['desktop', false]])('%s: a title that is open in the player offers the player, not Resume or From start', async (_, phone) => {
  if (phone) phoneWidth()
  const play = vi.fn<PlayFn>()
  const client = acquisitionClient(noRetry)
  const { queryKey } = progressQuery('m1')
  client.setQueryDefaults(queryKey, { staleTime: Infinity })
  client.setQueryData(queryKey, { position_ms: 1_200_000, duration_ms: 7_000_000, watched: false } as never)
  const tree = (open: string | null) => <OpenItemContext.Provider value={open}><TitleDetail title={movie} startCollapsed={false} /></OpenItemContext.Provider>
  mount(movie, null, play, { client, page: tree('m1') })
  fireEvent.click(await screen.findByRole('button', { name: 'Open player' }))
  expect(play).toHaveBeenCalledWith(expect.objectContaining({ id: 'm1' }))
  expect(screen.queryByRole('button', { name: /^Resume/ })).toBeNull()
  expect(screen.queryByRole('button', { name: 'Play from beginning' })).toBeNull()
  cleanup()
  mount(movie, null, play, { client, page: tree('m2') }) // another title plays
  expect(await screen.findByRole('button', { name: phone ? /^Resume/ : /^Play.*left/ })).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Open player' })).toBeNull()
})

test("wide: a film that is partly watched has Play from beginning beside Play, and an unwatched film has not", async () => {
  const play = vi.fn<PlayFn>()
  const client = acquisitionClient(noRetry)
  const { queryKey } = progressQuery('m1')
  client.setQueryDefaults(queryKey, { staleTime: Infinity })
  client.setQueryData(queryKey, { position_ms: 1_200_000, duration_ms: 7_000_000, watched: false } as never)
  mount(movie, null, play, { client })
  const fromStart = await screen.findByRole('button', { name: 'Play from beginning' })
  expect(fromStart.previousElementSibling).toBe(screen.getByRole('button', { name: /^Play.*left/ }))
  fireEvent.click(fromStart)
  expect(play).toHaveBeenLastCalledWith(expect.objectContaining({ id: 'm1', startMs: 0 }))
  cleanup()
  client.setQueryData(queryKey, null as never)
  mount(movie, null, play, { client })
  await screen.findByRole('button', { name: /^Play/ })
  expect(screen.queryByRole('button', { name: 'Play from beginning' })).toBeNull()
})

test("wide: a series' next episode that is partly watched has Play from beginning beside Resume", async () => {
  vi.mocked(loadSeriesProgress).mockResolvedValueOnce({ items: [{ episode_id: 'e1', position_ms: 1_200_000, duration_ms: 2_700_000, watched: false }], next_episode_id: 'e1' } as never)
  const play = vi.fn<PlayFn>()
  mount(series, null, play)
  const resume = await screen.findByRole('button', { name: 'Resume S1·E1' })
  const fromStart = resume.nextElementSibling as HTMLElement
  expect(fromStart).toHaveAccessibleName('Play from beginning')
  fireEvent.click(fromStart)
  expect(play).toHaveBeenLastCalledWith(expect.objectContaining({ id: 'e1', startMs: 0 }))
})

/* ---- no Play, and why ---- */

const noFilm = { kind: 'movie', movie: { ...(movie as { movie: object }).movie, files: [] } } as unknown as LoadedTitle
const NO_FILM = 'This film has no file on the server, so it cannot be played.'
const NO_SERIES = 'No episode of this series is on the server, so there is nothing to play.'

test.each([['desktop', false], ['phone', true]])('%s: a film without a file says why it has no Play', async (_, phone) => {
  if (phone) phoneWidth()
  mount(noFilm, null, undefined, { acquisition: false })
  expect(await screen.findByText(NO_FILM)).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: /^(Play|Resume)/ })).toBeNull()
  cleanup()
  mount(movie, null, undefined, { acquisition: false })
  expect(await screen.findByRole('button', { name: /^Play/ })).toBeInTheDocument()
  expect(screen.queryByText(NO_FILM)).toBeNull()
})

test('a series says why it has no Play only when the server holds none of its episodes', async () => {
  vi.mocked(loadSeriesEpisodes).mockResolvedValueOnce({ seasons: guide.seasons, items: guide.items.map((e) => ({ ...e, availability: 'missing', playable: false })) } as never)
  mount(series, null)
  expect(await screen.findByText(NO_SERIES)).toBeInTheDocument()
  cleanup()
  mount(series, null)
  await screen.findByRole('button', { name: /^Play S1/ })
  expect(screen.queryByText(NO_SERIES)).toBeNull()
})

/* ---- the number of seasons ---- */

test.each([['desktop', false], ['phone', true]])('%s: the specials are not counted as a season', async (_, phone) => {
  if (phone) phoneWidth()
  const withSpecials = { kind: 'series', series: { ...(series as { series: object }).series, seasons: [0, 1, 2].map((number) => ({ id: `se${number}`, number })) } } as unknown as LoadedTitle
  mount(withSpecials, null)
  await waitFor(() => expect(document.body).toHaveTextContent('2 seasons'))
  expect(document.body).not.toHaveTextContent('3 seasons')
})
