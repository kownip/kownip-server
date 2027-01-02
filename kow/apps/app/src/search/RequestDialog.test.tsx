// The Request dialog: its body per kind, the single-server dropdown, the advanced fields only with `request_advanced`, and moss's refusals.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react'
import { PHONE_QUERY } from '@kow/shared'
import { RequestDialog } from './RequestDialog'
import { draftFrom, folderProblem, requestBody, requestStateText } from './requests'
import type { TitleRequest } from '../queries/requests'
import { FILM_OPTIONS, NOT_ADMIN, OtherRequest, SERIES_OPTIONS, asked, created, held, meta, mount, noLibraries, refuse, season, server } from './testRequests'

beforeEach(() => { vi.stubGlobal('scrollTo', vi.fn()) })
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const foot = () => document.querySelector<HTMLElement>('.drawer.tdlg .drawer-foot')!
const footButton = (name: string | RegExp) => within(foot()).getByRole('button', { name })
/** The Request dialog's second view. */
const openMore = async () => fireEvent.click(await screen.findByRole('button', { name: 'More Options' }))
const done = () => fireEvent.click(footButton('Done'))
/** The columns of a season's row: name, episodes, year. */
const seasonRow = (name: string) => [...screen.getByRole('checkbox', { name }).closest('label')!.children].slice(1).map((cell) => cell.textContent)

test('dialog: with no library open, the reason stands in place of the form and there is no Request button', async () => {
  server({ 'GET /api/v1/auth/me': NOT_ADMIN, 'GET /api/v1/requests/options': noLibraries(SERIES_OPTIONS(false)) })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  expect(await screen.findByText('You have no library for series. Ask an administrator for access.')).toBeInTheDocument()
  expect(screen.queryByRole('checkbox')).toBeNull()
  expect(screen.queryByRole('button', { name: 'Request' })).toBeNull()
  expect(footButton('Close')).toBeEnabled()
})

test('dialog: a season another user asked for is marked, cannot be picked and is not sent', async () => {
  const moss = server({ 'GET /api/v1/requests': asked([season(1)]), 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  const first = await screen.findByRole('checkbox', { name: 'Season 1' })
  await waitFor(() => expect(first).toBeDisabled())
  expect(first).not.toBeChecked()
  expect(screen.getByText('Requested')).toBeInTheDocument()
  expect(screen.getByRole('checkbox', { name: 'Season 2' })).toBeChecked()
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1', library_id: 'tv', seasons: [2] }]))
})

// The page behind an open dialog is hidden from roles, so the button is found by its text.
const elsewhere = () => screen.getByText('Elsewhere')

test('a request in flight elsewhere disables the Request button of the dialog', async () => {
  const post = held([201, created('pending')])
  server({ 'POST /api/v1/requests': post.reply, 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mount(<><RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} /><OtherRequest /></>)
  await waitFor(() => expect(footButton('Request')).toBeEnabled())
  fireEvent.click(elsewhere())
  await waitFor(() => expect(footButton('Request')).toBeDisabled())
  post.release()
})

test('dialog: the server dropdown shows the one server and is disabled', async () => {
  server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)] })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  const serverPick = await screen.findByRole('group', { name: /^Server: / })
  expect(serverPick).toHaveAttribute('aria-disabled', 'true')
  expect(screen.getByText('kownip knows one server.')).toBeInTheDocument()
})

test('dialog without request_advanced: only the library and the seasons, and the body has only those', async () => {
  const moss = server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  expect(await screen.findByRole('button', { name: 'Library: TV' })).toBeInTheDocument()
  for (const name of [/^Quality Profile/, /^Download Client/, /^Monitor/, /^Series Type/]) expect(screen.queryByRole('button', { name })).toBeNull()
  expect(screen.queryByLabelText('Tags')).toBeNull()
  expect(screen.queryByLabelText('Folder Name')).toBeNull()
  expect(screen.queryByRole('switch', { name: 'Search Now' })).toBeNull()
  expect(screen.queryByRole('button', { name: 'More Options' })).toBeNull()
  // Specials are not picked by default; seasons 1 and 2 are.
  expect(screen.getByRole('checkbox', { name: 'Specials' })).not.toBeChecked()
  expect(screen.getByRole('checkbox', { name: 'Season 1' })).toBeChecked()
  expect(seasonRow('Season 1')).toEqual(['Season 1', '10 episodes', '2019'])
  fireEvent.click(screen.getByRole('checkbox', { name: 'Season 2' }))
  fireEvent.click(screen.getByRole('button', { name: 'Library: TV' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Anime' }))
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1', library_id: 'anime', seasons: [1] }]))
})

test('dialog: the seasons follow the library, so a library holding the series in absolute order lists its own', async () => {
  const absolute = [{ number: 1, name: 'Season 1', episode_count: 18, available_count: 0, air_date: '2019-04-01' }]
  const moss = server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false, absolute)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  await screen.findByRole('checkbox', { name: 'Season 1' })
  expect(seasonRow('Season 1')).toEqual(['Season 1', '10 episodes', '2019'])
  fireEvent.click(screen.getByRole('button', { name: 'Library: TV' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Anime' }))
  await waitFor(() => expect(seasonRow('Season 1')).toEqual(['Season 1', '18 episodes', '2019']))
  expect(screen.queryByRole('checkbox', { name: 'Season 2' })).toBeNull()
  expect(screen.getByRole('checkbox', { name: 'Season 1' })).toBeChecked()
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1', library_id: 'anime', seasons: [1] }]))
})

test('dialog: a series with no season picked cannot be requested', async () => {
  server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  // Partly picked (no specials): the first click picks every season, the second clears them.
  fireEvent.click(await screen.findByRole('checkbox', { name: 'All Seasons' }))
  expect(screen.getByRole('checkbox', { name: 'Specials' })).toBeChecked()
  fireEvent.click(screen.getByRole('checkbox', { name: 'All Seasons' }))
  expect(footButton('Select Seasons')).toBeDisabled()
  expect(within(foot()).queryByRole('button', { name: 'Request' })).toBeNull()
  fireEvent.click(screen.getByRole('checkbox', { name: 'Season 2' }))
  expect(footButton('Request')).toBeEnabled()
})

test('dialog, series with request_advanced: the body has the changed advanced fields', async () => {
  const moss = server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(true)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Quality Profile: HD-1080p' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Ultra-HD' }))
  fireEvent.change(screen.getByLabelText('Tags'), { target: { value: 'kids' } })
  await openMore()
  fireEvent.click(screen.getByRole('button', { name: 'Download Client: Automatic' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'SABnzbd (Usenet)' }))
  fireEvent.click(screen.getByRole('button', { name: 'Monitor: All Episodes' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Future Episodes' }))
  fireEvent.click(screen.getByRole('button', { name: 'Monitor New Seasons: Automatic' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'None' }))
  fireEvent.click(screen.getByRole('button', { name: 'Series Type: Standard' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Anime' }))
  fireEvent.change(screen.getByLabelText('Folder Name'), { target: { value: 'Ashfall (2019)' } })
  fireEvent.click(screen.getByRole('switch', { name: 'Search Now' }))
  expect(screen.queryByRole('button', { name: /^Minimum Availability/ })).toBeNull()
  done()
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{
    metadata_id: 's1', library_id: 'tv', seasons: [1, 2], profile_id: 'p2', client_id: 'c1', tags: ['kids'], folder: 'Ashfall (2019)',
    search: false, monitor: 'future', monitor_new_seasons: 'none', series_type: 'anime',
  }]))
})

test('dialog, film with request_advanced: minimum availability and no series fields', async () => {
  const moss = server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)] })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  fireEvent.click(await screen.findByRole('button', { name: 'Minimum Availability: Released' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'In Cinemas' }))
  expect(screen.queryByRole('button', { name: /^Monitor/ })).toBeNull()
  expect(screen.queryByRole('button', { name: /^Series Type/ })).toBeNull()
  done()
  expect(screen.queryByRole('group', { name: 'Seasons' })).toBeNull()
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 'm1', library_id: 'films', minimum_availability: 'in_cinemas' }]))
})

test('dialog: a bad folder name is refused before it is sent', async () => {
  const moss = server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)] })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  fireEvent.change(await screen.findByLabelText('Folder Name'), { target: { value: 'Films/Night Train' } })
  expect(screen.getByRole('alert')).toHaveTextContent('cannot contain "/"')
  done()
  expect(screen.getByRole('button', { name: 'More Options' })).toHaveAccessibleDescription('Check the folder name.')
  expect(footButton('Request')).toBeDisabled()
  expect(moss.posts()).toEqual([])
})

test('dialog: folder_taken shows under the folder field', async () => {
  server({
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)],
    'POST /api/v1/requests': refuse(409, 'folder_taken', 'taken', { field: 'folder', path: 'Night Train (2020)' }),
  })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  fireEvent.change(await screen.findByLabelText('Folder Name'), { target: { value: 'Night Train (2020)' } })
  done()
  expect(screen.queryByLabelText('Folder Name')).toBeNull()
  fireEvent.click(footButton('Request'))
  expect(await screen.findByText('The folder "Night Train (2020)" holds other files. Choose another folder.')).toBeInTheDocument()
  expect(screen.getByRole('dialog', { name: 'More Options' })).toBeInTheDocument()
  expect(screen.getByLabelText('Folder Name')).toHaveFocus()
})

test('dialog: an invalid client shows under the client field', async () => {
  server({
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)],
    'POST /api/v1/requests': refuse(400, 'invalid_request', 'The download client cannot take this title.', { field: 'client_id' }),
  })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  fireEvent.click(await screen.findByRole('button', { name: 'Download Client: Automatic' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'SABnzbd (Usenet)' }))
  done()
  fireEvent.click(footButton('Request'))
  expect(await screen.findByText('The download client cannot take this title.')).toBeInTheDocument()
  expect(within(foot()).queryByRole('alert')).toBeNull()
})

test('dialog: missing_permission names the field in the footer', async () => {
  server({
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)],
    'POST /api/v1/requests': refuse(403, 'missing_permission', 'no', { permission: 'request_advanced', field: 'minimum_availability' }),
  })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  fireEvent.click(await screen.findByRole('button', { name: 'Minimum Availability: Released' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Announced' }))
  done()
  fireEvent.click(footButton('Request'))
  expect(await within(foot()).findByRole('alert')).toHaveTextContent('You do not have permission to set the minimum availability.')
})

test('dialog: options that cannot load show the reason', async () => {
  server({ 'GET /api/v1/requests/options': refuse(400, 'invalid_request', 'Unknown title.') })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  expect(await screen.findByRole('alert')).toHaveTextContent('Unknown title.')
  expect(footButton('Request')).toBeDisabled()
})

const ADVANCED_SELECTS = [/^Download Client/, /^Monitor:/, /^Monitor New Seasons/, /^Series Type/]

test('dialog: the advanced fields are in More options, not in the first view, and Tags are in the first view', async () => {
  server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(true)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  expect(await screen.findByRole('dialog', { name: 'Request Series' })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Quality Profile: HD-1080p' })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'More Options' })).toHaveAccessibleDescription('Download client, monitoring, folder name')
  expect(screen.getByLabelText('Tags')).toBeInTheDocument()
  for (const name of ADVANCED_SELECTS) expect(screen.queryByRole('button', { name })).toBeNull()
  expect(screen.queryByLabelText('Folder Name')).toBeNull()
  expect(screen.queryByRole('switch', { name: 'Search Now' })).toBeNull()
  expect(screen.queryByRole('group', { name: /^Server: / })).toBeNull()

  await openMore()
  expect(screen.getByRole('dialog', { name: 'More Options' })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Download Client: Automatic' })).toHaveFocus()
  for (const name of ADVANCED_SELECTS) expect(screen.getByRole('button', { name })).toBeInTheDocument()
  expect(screen.getByLabelText('Folder Name')).toBeInTheDocument()
  expect(screen.queryByLabelText('Tags')).toBeNull()
  expect(screen.getByRole('switch', { name: 'Search Now' })).toBeInTheDocument()
  expect(screen.queryByRole('checkbox', { name: 'Season 1' })).toBeNull()
  expect(within(foot()).queryByRole('button', { name: 'Request' })).toBeNull()
})

test.each([
  ['Escape', () => fireEvent.keyDown(screen.getByLabelText('Folder Name'), { key: 'Escape' })],
  ['a close request', () => fireEvent(screen.getByRole('dialog'), new Event('cancel', { cancelable: true }))],
  ['the back arrow', () => fireEvent.click(screen.getByRole('button', { name: 'Back to the Request' }))],
])('dialog: %s in More options goes back to the request and keeps the choices', async (_how, close) => {
  const moss = server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(true)] })
  const onClose = vi.fn()
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={onClose} />)
  fireEvent.click(await screen.findByRole('checkbox', { name: 'Season 2' }))
  // A tag that is typed and not added stays too.
  fireEvent.change(screen.getByLabelText('Tags'), { target: { value: 'kids' } })
  await openMore()
  fireEvent.click(screen.getByRole('switch', { name: 'Search Now' }))
  close()
  expect(onClose).not.toHaveBeenCalled()
  expect(screen.getByRole('dialog', { name: 'Request Series' })).toBeInTheDocument()
  const more = screen.getByRole('button', { name: 'More Options' })
  expect(more).toHaveFocus()
  expect(more).toHaveAccessibleDescription('Changed: Search Now')
  expect(screen.getByRole('checkbox', { name: 'Season 2' })).not.toBeChecked()
  expect(screen.getByLabelText('Tags')).toHaveValue('kids')
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1', library_id: 'tv', seasons: [1], tags: ['kids'], search: false }]))
})

test('dialog: on a phone a close in More options closes the whole dialog, and the back arrow goes back', async () => {
  vi.stubGlobal('matchMedia', (query: string) => ({ matches: query === PHONE_QUERY, addEventListener: vi.fn(), removeEventListener: vi.fn() }))
  server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)] })
  const onClose = vi.fn()
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={onClose} />)
  await openMore()
  fireEvent.click(screen.getByRole('button', { name: 'Back to the Request' }))
  expect(onClose).not.toHaveBeenCalled()
  await openMore()
  fireEvent.keyDown(screen.getByLabelText('Folder Name'), { key: 'Escape' })
  expect(onClose).toHaveBeenCalledTimes(1)
})

test('dialog: a typed tag that is not valid is shown on the first view and is not sent', async () => {
  const moss = server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)] })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  fireEvent.change(await screen.findByLabelText('Tags'), { target: { value: 'not_valid!' } })
  fireEvent.click(footButton('Request'))
  expect(screen.getByRole('dialog', { name: 'Request Movie' })).toBeInTheDocument()
  expect(screen.getByRole('alert')).toBeInTheDocument()
  expect(screen.getByLabelText('Tags')).toHaveFocus()
  expect(moss.posts()).toEqual([])
})

test('dialog: the poster of the title is behind the header, and a title without one has no picture', async () => {
  vi.stubGlobal('devicePixelRatio', 1)
  server({
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)],
    'GET /api/v1/metadata/m1': [200, { ...meta('m1', 'movie'), poster_url: '/images/movies/m1/poster' }],
  })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await waitFor(() => expect(document.querySelector('.drawer img')).toHaveAttribute('src', '/images/movies/m1/poster?w=960'))
  cleanup()
  const moss = server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await screen.findByRole('dialog', { name: 'Request Movie' })
  await waitFor(() => expect(moss.gets('/api/v1/metadata/m1')).toBe(1))
  expect(document.querySelector('.drawer img')).toBeNull()
})

test('requestBody: the defaults give the library and seasons only', () => {
  const o = SERIES_OPTIONS(true)
  expect(requestBody(o, draftFrom(o))).toEqual({ metadata_id: 's1', library_id: 'tv', seasons: [1, 2] })
  const f = FILM_OPTIONS(true)
  expect(requestBody(f, draftFrom(f))).toEqual({ metadata_id: 'm1', library_id: 'films' })
})

test('requestBody: the library profile is not sent as a pick, and advanced fields never go without the permission', () => {
  const o = SERIES_OPTIONS(true)
  expect(requestBody(o, { ...draftFrom(o), library_id: 'anime', profile_id: 'p2' })).toEqual({ metadata_id: 's1', library_id: 'anime', seasons: [1, 2] })
  const basic = SERIES_OPTIONS(false)
  expect(requestBody(basic, { ...draftFrom(basic), search: false, monitor: 'none', folder: 'X' })).toEqual({ metadata_id: 's1', library_id: 'tv', seasons: [1, 2] })
})

test('folderProblem: one path segment', () => {
  expect(folderProblem('')).toBeNull()
  expect(folderProblem('Night Train (2020)')).toBeNull()
  expect(folderProblem('.')).toMatch(/"\."/)
  expect(folderProblem('..')).toMatch(/"\.\."/)
  expect(folderProblem('a\\b')).toMatch(/cannot contain/)
  expect(folderProblem('a\u0001b')).toMatch(/control/)
  expect(folderProblem('é'.repeat(128))).toMatch(/too long/)
})

test('requestStateText: a series request adds its episode count; a partly found one reads Not found yet with the reason and the next try', () => {
  const now = Date.parse('2026-11-27T12:00:00Z')
  const r = (over: object) => ({ ...created('wanted'), kind: 'episode', ...over }) as unknown as TitleRequest
  expect(requestStateText(r({ state: 'grabbed', episodes_total: 12, episodes_covered: 6 }), now)).toBe('Found a release; downloading. 6 of 12 episodes.')
  expect(requestStateText(r({ episodes_total: 12, episodes_covered: 8, reason: 'No release found yet for 4 of 12 episodes (E2–E5)', next_search_at: '2026-11-27T12:10:00Z' }), now))
    .toBe('Not found yet. No release found yet for 4 of 12 episodes (E2–E5). Tries again in 10 min. 8 of 12 episodes.')
  expect(requestStateText(r({ episodes_total: 12, episodes_covered: 0 }), now)).toBe('Requested. kownip searches until it finds a release. 0 of 12 episodes.')
  // A film and a single episode: no count.
  expect(requestStateText(created('grabbed') as unknown as TitleRequest, now)).toBe('Found a release; downloading.')
  expect(requestStateText(r({ state: 'grabbed', episodes_total: 1, episodes_covered: 0 }), now)).toBe('Found a release; downloading.')
})
