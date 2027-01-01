// The title editing dialogs Manage files, History, Edit and Delete: what each one sends, how it shows moss's refusals,
// and that each is a centred modal on a wide screen and a bottom drawer at phone width.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { useState, type ReactNode } from 'react'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { ManageFilesDialog } from './ManageFilesDialog'
import { HistoryDialog } from './HistoryDialog'
import { EditTitleDialog } from './EditTitleDialog'
import { DeleteTitleDialog } from './DeleteTitleDialog'
import type { TitleRef } from '../queries/titleAdmin'
import { acquisitionClient } from '../testAcquisition'

beforeEach(() => { vi.stubGlobal('scrollTo', vi.fn()) })
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const SERIES: TitleRef = { kind: 'series', id: 's1', title: 'Ashfall' }
const MOVIE: TitleRef = { kind: 'movie', id: 'm1', title: 'Night Train' }

const file = (id: string, rel_path: string, episode?: [number, number]) => ({
  id, library_id: 'l1', rel_path, size: 1_500_000_000, quality: { key: 'webdl-1080p', name: 'WEBDL-1080p' }, languages: ['English'],
  release_group: 'GRP', quality_source: 'name', episodes: episode ? [{ id: `e${episode.join('.')}`, season: episode[0], number: episode[1] }] : [],
  custom_format_score: 10, custom_formats: [], health: null as unknown,
})
const health = (state: string, extra: Record<string, unknown> = {}) =>
  ({ state, last_check_at: new Date(Date.now() - 2 * 3_600_000).toISOString(), next_check_at: '2026-12-01T00:00:00Z', missing_count: 0, ...extra })
const streamed = (h: unknown) => ({ ...file('f9', 'Night Train (2020)/Night Train.mkv'), health: h })
const SERIES_SETTINGS = { id: 's1', library_id: 'l1', monitored: true, profile_id: null, tags: ['anime'], path: 'Ashfall', series_type: 'standard', monitor_new_seasons: 'all', episode_order: 'seasons' }
const MOVIE_SETTINGS = { id: 'm1', library_id: 'l2', monitored: true, profile_id: 'p1', tags: [], path: null, minimum_availability: 'released' }

type Call = { method: string; path: string; query: string; body?: unknown }
type Answer = [number, unknown?]
/** A fake moss. `answers` replaces the answer to "METHOD /path" (the path without the query). */
function server(answers: Record<string, Answer> = {}) {
  const calls: Call[] = []
  const json = (status: number, body?: unknown) => (status === 204 ? new Response(null, { status }) : new Response(JSON.stringify(body ?? {}), { status }))
  const fixed: Record<string, Answer> = {
    'GET /api/v1/auth/me': [200, { id: 'u1', username: 'ada', display_name: 'Ada', is_admin: true }],
    'GET /api/v1/admin/series/s1/files': [200, { items: [file('f1', 'Ashfall/Season 1/Ashfall S01E01.mkv', [1, 1]), file('f2', 'Ashfall/Season 1/Ashfall S01E02.mkv', [1, 2])] }],
    'GET /api/v1/admin/movies/m1/files': [200, { items: [file('f9', 'Night Train (2020)/Night Train.mkv')] }],
    'GET /api/v1/admin/qualities': [200, { items: [{ key: 'webdl-1080p', name: 'WEBDL-1080p' }, { key: 'bluray-1080p', name: 'Bluray-1080p' }] }],
    'POST /api/v1/admin/files/delete': [200, { deleted: ['f1'], missing: [], failed: [] }],
    'PATCH /api/v1/admin/files/f1': [200, file('f1', 'x')],
    'GET /api/v1/admin/series/s1/history': [200, { items: [
      { id: 'h1', event: 'grabbed', episode: { id: 'e1', season: 1, number: 1 }, source_title: 'Ashfall.S01E01.1080p-GRP', quality: 'webdl-1080p', quality_name: 'WEBDL-1080p', grab_id: 'g1', data: {}, created_at: '2026-11-01T10:00:00Z' },
      { id: 'h2', event: 'file_deleted', episode: null, source_title: 'old.mkv', quality: null, grab_id: null, data: {}, created_at: '2026-10-01T10:00:00Z' },
    ], next_cursor: 'c2' }],
    'GET /api/v1/admin/movies/m1/history': [200, { items: [], next_cursor: null }],
    'POST /api/v1/admin/history/h1/failed': [204],
    'GET /api/v1/admin/series/s1/settings': [200, SERIES_SETTINGS],
    'GET /api/v1/admin/movies/m1/settings': [200, MOVIE_SETTINGS],
    'PATCH /api/v1/admin/series/s1/settings': [200, SERIES_SETTINGS],
    'PATCH /api/v1/admin/movies/m1/settings': [200, MOVIE_SETTINGS],
    'GET /api/v1/admin/quality-profiles': [200, { items: [{ id: 'p1', name: 'HD-1080p' }, { id: 'p2', name: 'Ultra-HD' }] }],
    'GET /api/v1/admin/tags': [200, { items: [{ name: 'anime', titles: 3, indexers: 1, download_clients: 0 }, { name: 'kids', titles: 1, indexers: 0, download_clients: 1 }] }],
    'DELETE /api/v1/admin/series/s1': [204],
    'DELETE /api/v1/admin/movies/m1': [204],
  }
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const [path = '', query = ''] = String(url).split('?')
    const method = init?.method ?? 'GET'
    calls.push({ method, path, query, body: init?.body ? JSON.parse(String(init.body)) : undefined })
    const answer = answers[`${method} ${path}`] ?? fixed[`${method} ${path}`] ?? [404, { error: { code: 'not_found', message: 'no' } }]
    return json(answer[0], answer[1])
  }))
  return { calls, writes: () => calls.filter((c) => c.method !== 'GET') }
}
const refuse = (code: string, message: string, details?: unknown): Answer => [code === 'library_busy' ? 409 : code === 'files_not_writable' ? 403 : code === 'files_not_deleted' ? 500 : 400, { error: { code, message, details } }]

const phoneWidth = () => vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))

function mount(node: ReactNode, newClient = acquisitionClient) {
  render(
    <QueryClientProvider client={newClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider><MemoryRouter><ToastProvider>{node}</ToastProvider></MemoryRouter></AuthProvider>
    </QueryClientProvider>,
  )
}
const foot = () => document.querySelector<HTMLElement>('.drawer.tdlg .drawer-foot')!
const footButton = (name: string | RegExp) => within(foot()).getByRole('button', { name })
/** The question of a title dialog. It is on a layer of its own: inside the dialog, a short one cuts it off. */
const confirmDialog = async () => {
  const dialog = await screen.findByRole('alertdialog')
  expect(dialog.closest('.drawer.tdlg')).toBeNull()
  return dialog
}

test('manage files: shows the files moss could not delete, and a read-only library', async () => {
  server({ 'POST /api/v1/admin/files/delete': [200, { deleted: [], missing: [], failed: [{ id: 'f2', reason: 'permission denied' }] }] })
  mount(<ManageFilesDialog title={SERIES} onClose={vi.fn()} onDeleteTitle={vi.fn()} />)
  fireEvent.click(await screen.findByRole('checkbox', { name: 'Select all files' }))
  fireEvent.click(footButton('Delete 2'))
  fireEvent.click(within(await confirmDialog()).getByRole('button', { name: 'Delete' }))
  const alert = await within(foot()).findByRole('alert')
  expect(alert).toHaveTextContent('1 file could not be deleted.')
  expect(alert).toHaveTextContent('Ashfall/Season 1/Ashfall S01E02.mkv: permission denied')
  cleanup()

  server({ 'POST /api/v1/admin/files/delete': refuse('files_not_writable', 'read-only') })
  mount(<ManageFilesDialog title={SERIES} onClose={vi.fn()} onDeleteTitle={vi.fn()} />)
  fireEvent.click(await screen.findByRole('checkbox', { name: 'Select Ashfall S01E01.mkv' }))
  fireEvent.click(footButton('Delete 1'))
  fireEvent.click(within(await confirmDialog()).getByRole('button', { name: 'Delete' }))
  expect(await within(foot()).findByRole('alert')).toHaveTextContent('kownip cannot write to the library folder')
})

test('manage files: the delete offers to stop monitoring what loses its last file, on by default', async () => {
  const twoOfOne = [file('f1', 'A/S01E01.mkv', [1, 1]), file('f2', 'A/S01E01 4K.mkv', [1, 1]), file('f3', 'A/S01E02.mkv', [1, 2])]
  const deletes = (moss: ReturnType<typeof server>) => moss.writes().map((c) => c.body)
  const open = async (...names: string[]) => {
    const moss = server({ 'GET /api/v1/admin/series/s1/files': [200, { items: twoOfOne }] })
    mount(<ManageFilesDialog title={SERIES} onClose={vi.fn()} onDeleteTitle={vi.fn()} />)
    for (const name of names) fireEvent.click(await screen.findByRole('checkbox', { name: `Select ${name}` }))
    fireEvent.click(footButton(`Delete ${names.length}`))
    return { moss, confirm: within(await confirmDialog()) }
  }

  // The episode keeps its other file: nothing to ask.
  const kept = await open('S01E01.mkv')
  expect(kept.confirm.queryByRole('checkbox', { name: 'Stop monitoring' })).toBeNull()
  fireEvent.click(kept.confirm.getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(deletes(kept.moss)).toEqual([{ ids: ['f1'], unmonitor: false }]))
  cleanup()

  const last = await open('S01E01.mkv', 'S01E02.mkv')
  expect(last.confirm.getByRole('checkbox', { name: 'Stop monitoring' })).toBeChecked()
  fireEvent.click(last.confirm.getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(deletes(last.moss)).toEqual([{ ids: ['f1', 'f3'], unmonitor: true }]))
  cleanup()

  const off = await open('S01E02.mkv')
  fireEvent.click(off.confirm.getByRole('checkbox', { name: 'Stop monitoring' }))
  fireEvent.click(off.confirm.getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(deletes(off.moss)).toEqual([{ ids: ['f3'], unmonitor: false }]))
})

test('manage files: the delete of every file of a movie is the delete of the movie; one of two is a file delete', async () => {
  const two = [file('f1', 'Night Train (2020)/Night Train.mkv'), file('f2', 'Night Train (2020)/Night Train 4K.mkv')]
  const moss = server({ 'GET /api/v1/admin/movies/m1/files': [200, { items: two }] })
  const onDeleteTitle = vi.fn()
  mount(<ManageFilesDialog title={MOVIE} onClose={vi.fn()} onDeleteTitle={onDeleteTitle} />)
  fireEvent.click(await screen.findByRole('checkbox', { name: 'Select Night Train 4K.mkv' }))
  fireEvent.click(footButton('Delete 1'))
  const confirm = within(await confirmDialog())
  expect(confirm.queryByRole('checkbox')).toBeNull()
  fireEvent.click(confirm.getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(moss.writes().map((c) => c.body)).toEqual([{ ids: ['f2'], unmonitor: false }]))
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull())
  expect(onDeleteTitle).not.toHaveBeenCalled()

  fireEvent.click(screen.getByRole('checkbox', { name: 'Select all files' }))
  fireEvent.click(footButton('Delete'))
  expect(onDeleteTitle).toHaveBeenCalledOnce()
  expect(screen.queryByRole('alertdialog')).toBeNull()
  expect(moss.writes()).toHaveLength(1)
})

test('manage files: Edit sends only the changed quality, languages and release group', async () => {
  const moss = server()
  mount(<ManageFilesDialog title={SERIES} onClose={vi.fn()} onDeleteTitle={vi.fn()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Edit Ashfall S01E01.mkv' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Quality: WEBDL-1080p' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Bluray-1080p' }))
  fireEvent.change(screen.getByLabelText('Languages'), { target: { value: 'English, French' } })
  fireEvent.change(screen.getByLabelText('Release group'), { target: { value: '' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(moss.writes()).toEqual([
    { method: 'PATCH', path: '/api/v1/admin/files/f1', query: '', body: { quality: 'bluray-1080p', languages: ['English', 'French'], release_group: null } },
  ]))
})

test('manage files: a refused edit shows moss\'s message', async () => {
  server({ 'PATCH /api/v1/admin/files/f1': refuse('invalid_request', 'Unknown language: Klingon.') })
  mount(<ManageFilesDialog title={SERIES} onClose={vi.fn()} onDeleteTitle={vi.fn()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Edit Ashfall S01E01.mkv' }))
  fireEvent.change(screen.getByLabelText('Languages'), { target: { value: 'Klingon' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('Unknown language: Klingon.')).toBeInTheDocument()
})

test('manage files: Check now runs the check, shows busy, then updates the row', async () => {
  let answer: (r: Response) => void = () => {}
  const moss = server({ 'GET /api/v1/admin/movies/m1/files': [200, { items: [streamed(health('suspect', { missing_count: 1 }))] }] })
  const fetcher = vi.mocked(fetch)
  const plain = fetcher.getMockImplementation()!
  fetcher.mockImplementation(async (url, init) => {
    if (init?.method === 'POST' && String(url).endsWith('/health-check')) {
      moss.calls.push({ method: 'POST', path: String(url), query: '' })
      return new Promise<Response>((resolve) => { answer = resolve })
    }
    return plain(url, init)
  })
  mount(<ManageFilesDialog title={MOVIE} onClose={vi.fn()} onDeleteTitle={vi.fn()} />)
  expect(await screen.findByText('Checking again soon')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Check now Night Train.mkv' }))
  const busy = await screen.findByRole('button', { name: 'Check now Night Train.mkv' })
  await waitFor(() => expect(busy).toBeDisabled())
  expect(busy).toHaveTextContent('Checking…')
  expect(busy).toHaveAttribute('aria-busy', 'true')
  expect(moss.writes()).toEqual([{ method: 'POST', path: '/api/v1/admin/files/f9/health-check', query: '' }])
  answer(new Response(JSON.stringify({ file_id: 'f9', health: health('healthy', { last_check_at: new Date().toISOString() }) }), { status: 200 }))
  expect(await screen.findByText('Healthy')).toBeInTheDocument()
  expect(screen.getByText('Checked just now')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Check now Night Train.mkv' })).toBeEnabled()
})

test('manage files: Check now shows a running check (409), and refreshes the list when the check removed the file', async () => {
  server({
    'GET /api/v1/admin/movies/m1/files': [200, { items: [streamed(health('healthy'))] }],
    'POST /api/v1/admin/files/f9/health-check': [409, { error: { code: 'already_running', message: 'a check is already running' } }],
  })
  mount(<ManageFilesDialog title={MOVIE} onClose={vi.fn()} onDeleteTitle={vi.fn()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Check now Night Train.mkv' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('A check is already running.')
  expect(screen.getByText('Healthy')).toBeInTheDocument()
  cleanup()

  let removed = false
  const moss = server({ 'POST /api/v1/admin/files/f9/health-check': [200, { file_id: 'f9', health: null }] })
  const fetcher = vi.mocked(fetch)
  const plain = fetcher.getMockImplementation()!
  fetcher.mockImplementation(async (url, init) => {
    if (String(url).endsWith('/movies/m1/files')) {
      moss.calls.push({ method: 'GET', path: String(url), query: '' })
      return new Response(JSON.stringify({ items: removed ? [] : [streamed(health('suspect'))] }), { status: 200 })
    }
    const res = await plain(url, init)
    if (String(url).endsWith('/health-check')) removed = true
    return res
  })
  mount(<ManageFilesDialog title={MOVIE} onClose={vi.fn()} onDeleteTitle={vi.fn()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Check now Night Train.mkv' }))
  expect(await screen.findByText('This title has no files.')).toBeInTheDocument()
})

test('history: a refusal to mark failed is shown', async () => {
  server({ 'POST /api/v1/admin/history/h1/failed': [409, { error: { code: 'history_not_failable', message: 'no', details: { event: 'grabbed' } } }] })
  mount(<HistoryDialog title={SERIES} onClose={vi.fn()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Mark failed' }))
  fireEvent.click(within(await confirmDialog()).getByRole('button', { name: 'Mark failed' }))
  expect(await within(foot()).findByRole('alert')).toHaveTextContent('This entry cannot be marked failed.')
})

test('history: a film with no history says so', async () => {
  server()
  mount(<HistoryDialog title={MOVIE} onClose={vi.fn()} />)
  expect(await screen.findByText('Nothing has happened to this title yet.')).toBeInTheDocument()
})

test('edit: a series sends the changed profile, type, new-season rule and tags', async () => {
  const moss = server()
  const onClose = vi.fn()
  mount(<EditTitleDialog title={SERIES} onClose={onClose} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Quality profile: Library default' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Ultra-HD' }))
  fireEvent.click(screen.getByRole('button', { name: 'Series type: Standard' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Anime' }))
  fireEvent.click(screen.getByRole('button', { name: 'Monitor new seasons: All Seasons' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'None' }))
  // A tag in use is offered; a new one is typed (trimmed and lower-cased); a chip can be removed.
  fireEvent.click(await screen.findByRole('button', { name: 'kids' }))
  fireEvent.click(screen.getByRole('button', { name: 'Remove tag anime' }))
  const tags = screen.getByLabelText('Tags')
  fireEvent.change(tags, { target: { value: '  HDR-10 ' } })
  fireEvent.keyDown(tags, { key: 'Enter' })
  expect(screen.getByRole('list', { name: 'Tags, chosen' })).toHaveTextContent(/hdr-10.*kids/)
  fireEvent.click(footButton('Save'))
  await waitFor(() => expect(moss.writes()).toEqual([{
    method: 'PATCH', path: '/api/v1/admin/series/s1/settings', query: '',
    body: { profile_id: 'p2', tags: ['hdr-10', 'kids'], series_type: 'anime', monitor_new_seasons: 'none' },
  }]))
  await waitFor(() => expect(onClose).toHaveBeenCalled())
})

test('edit: episode numbering shows the saved order, sends a change and reloads the seasons', async () => {
  const moss = server({ 'GET /api/v1/admin/series/s1/settings': [200, { ...SERIES_SETTINGS, episode_order: 'absolute' }] })
  const client = acquisitionClient({ defaultOptions: { queries: { retry: false } } })
  const reload = vi.spyOn(client, 'invalidateQueries')
  const onClose = vi.fn()
  render(
    <QueryClientProvider client={client}>
      <AuthProvider><MemoryRouter><ToastProvider><EditTitleDialog title={SERIES} onClose={onClose} /></ToastProvider></MemoryRouter></AuthProvider>
    </QueryClientProvider>,
  )
  fireEvent.click(await screen.findByRole('button', { name: 'Episode numbering: Absolute' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Seasons and episodes' }))
  expect(screen.getByRole('button', { name: 'Episode numbering: Seasons and episodes' })).toBeInTheDocument()
  fireEvent.click(footButton('Save'))
  await waitFor(() => expect(moss.writes()).toEqual([{
    method: 'PATCH', path: '/api/v1/admin/series/s1/settings', query: '', body: { episode_order: 'seasons' },
  }]))
  await waitFor(() => expect(onClose).toHaveBeenCalled())
  const keys = reload.mock.calls.map(([filters]) => JSON.stringify(filters?.queryKey))
  for (const key of [['title', 's1'], ['series-episodes', 's1'], ['series-progress', 's1']]) expect(keys).toContain(JSON.stringify(key))
})

test('edit: a bad tag is refused before anything is sent', async () => {
  const moss = server()
  mount(<EditTitleDialog title={SERIES} onClose={vi.fn()} />)
  const tags = await screen.findByLabelText('Tags')
  fireEvent.change(tags, { target: { value: 'two words' } })
  fireEvent.keyDown(tags, { key: 'Enter' })
  expect(await screen.findByRole('alert')).toHaveTextContent('use only the letters a to z')
  expect(tags).toHaveAttribute('aria-invalid', 'true')
  // Save with the bad text still in the field sends nothing.
  fireEvent.click(screen.getByRole('switch', { name: 'Monitored' }))
  fireEvent.click(footButton('Save'))
  expect(moss.writes()).toHaveLength(0)
})

test('edit: moss\'s refusal of the tags shows under the field', async () => {
  server({ 'PATCH /api/v1/admin/series/s1/settings': refuse('invalid_request', 'Too many tags.', { field: 'tags' }) })
  mount(<EditTitleDialog title={SERIES} onClose={vi.fn()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'kids' }))
  fireEvent.click(footButton('Save'))
  expect(await screen.findByText('Too many tags.')).toBeInTheDocument()
  expect(screen.getByLabelText('Tags')).toHaveAttribute('aria-invalid', 'true')
})

test('edit: a new path asks to move the files first, then sends it; a started move closes the dialog', async () => {
  const moss = server({ 'PATCH /api/v1/admin/series/s1/settings': [202, { id: 'j1', kind: 'title-move', promoted: false }] })
  const onClose = vi.fn()
  mount(<EditTitleDialog title={SERIES} onClose={onClose} />)
  fireEvent.change(await screen.findByLabelText('Path'), { target: { value: 'Ashfall (2024)/' } })
  fireEvent.click(footButton('Save'))
  const ask = await confirmDialog()
  expect(ask).toHaveTextContent('from "Ashfall" to "Ashfall (2024)"')
  expect(moss.writes()).toHaveLength(0)
  fireEvent.click(within(ask).getByRole('button', { name: 'Move' }))
  await waitFor(() => expect(moss.writes()).toEqual([{ method: 'PATCH', path: '/api/v1/admin/series/s1/settings', query: '', body: { path: 'Ashfall (2024)' } }]))
  await waitFor(() => expect(onClose).toHaveBeenCalled())
})

/* ---- Delete ---- */

test('delete: a plain confirm; Delete is on when the files are known, closes at once and sends the choices', async () => {
  const moss = server()
  const onDeleted = vi.fn()
  mount(<DeleteTitleDialog title={SERIES} onClose={vi.fn()} onDeleted={onDeleted} />)
  expect(screen.getByRole('dialog', { name: 'Delete Series' })).toHaveTextContent('Delete "Ashfall" from the library?')
  expect(screen.queryByRole('textbox')).toBeNull()
  const del = footButton('Delete')
  expect(del).toBeDisabled()
  await waitFor(() => expect(del).toBeEnabled())
  expect(screen.getByRole('checkbox', { name: 'Exclude from scans' })).toBeChecked()
  fireEvent.click(screen.getByRole('checkbox', { name: 'Exclude from scans' }))
  fireEvent.click(del)
  expect(onDeleted).toHaveBeenCalled()
  await waitFor(() => expect(moss.writes()).toEqual([{ method: 'DELETE', path: '/api/v1/admin/series/s1', query: 'delete_files=false&exclude=false', body: undefined }]))
})

test('delete: a movie goes with its files by default, and the dialog says what goes', async () => {
  const moss = server()
  mount(<DeleteTitleDialog title={MOVIE} onClose={vi.fn()} onDeleted={vi.fn()} />)
  const dialog = screen.getByRole('dialog', { name: 'Delete Movie' })
  expect(dialog).toHaveTextContent('"Night Train" leaves the library, with its history and the watch history of every user.')
  await screen.findByRole('checkbox', { name: 'Exclude from scans' })
  expect(dialog).toHaveTextContent('The files are deleted from disk. This cannot be undone.')
  expect(dialog).not.toHaveTextContent(/episode/i)
  const files = screen.getByRole('checkbox', { name: 'Delete the movie folder and its files' })
  const exclude = screen.getByRole('checkbox', { name: 'Exclude from scans' })
  expect(files).toBeChecked()
  expect(exclude).not.toBeChecked()
  // The files stay: an exclusion would also keep a later download of the movie out, so it is the person's choice.
  fireEvent.click(files)
  expect(exclude).not.toBeChecked()
  expect(dialog).toHaveTextContent('The next scan adds the movie again, because its files are still there.')
  fireEvent.click(exclude)
  expect(dialog).toHaveTextContent('It also skips a new download of the movie in the same folder.')
  fireEvent.click(files)
  fireEvent.click(footButton('Delete'))
  await waitFor(() => expect(moss.writes()).toEqual([{ method: 'DELETE', path: '/api/v1/admin/movies/m1', query: 'delete_files=true&exclude=false', body: undefined }]))
})

test('delete: a title that is completely on demand goes with its links, without a choice', async () => {
  const moss = server({ 'GET /api/v1/admin/series/s1/files': [200, { items: [streamed(health('healthy')), file('f2', 'Ashfall/Ashfall S01E02.kownip-stream', [1, 2])] }] })
  mount(<DeleteTitleDialog title={SERIES} onClose={vi.fn()} onDeleted={vi.fn()} />)
  expect(await screen.findByText(/It streams on demand/)).toBeInTheDocument()
  expect(screen.queryByRole('checkbox')).toBeNull()
  fireEvent.click(footButton('Delete'))
  await waitFor(() => expect(moss.writes()).toEqual([{ method: 'DELETE', path: '/api/v1/admin/series/s1', query: 'delete_files=true&exclude=false', body: undefined }]))
})

test('delete: a title that is partly on demand keeps the choice and says what happens to both parts', async () => {
  server({ 'GET /api/v1/admin/series/s1/files': [200, { items: [file('f1', 'Ashfall/Ashfall S01E01.mkv', [1, 1]), file('f2', 'Ashfall/Ashfall S01E02.kownip-stream', [1, 2])] }] })
  mount(<DeleteTitleDialog title={SERIES} onClose={vi.fn()} onDeleted={vi.fn()} />)
  const files = await screen.findByRole('checkbox', { name: 'Delete the series folder and its files' })
  expect(files).not.toBeChecked()
  expect(screen.getByText('The files and the links of what streams on demand stay.')).toBeInTheDocument()
  fireEvent.click(files)
  expect(screen.getByText(/and so are the links of what streams on demand/)).toBeInTheDocument()
})

test('delete: a refusal shows as a toast after the dialog has closed', async () => {
  server({ 'DELETE /api/v1/admin/movies/m1': refuse('files_not_deleted', 'x', { failed: [{ path: 'Night Train (2020)/Night Train.mkv', reason: 'busy' }], removed_file_ids: [] }) })
  function Host() {
    const [open, setOpen] = useState(true)
    return open ? <DeleteTitleDialog title={MOVIE} onClose={vi.fn()} onDeleted={() => setOpen(false)} /> : null
  }
  mount(<Host />)
  await waitFor(() => expect(footButton('Delete')).toBeEnabled())
  fireEvent.click(footButton('Delete'))
  expect(screen.queryByRole('dialog')).toBeNull()
  expect(await screen.findByText('Some files could not be deleted, so "Night Train" is kept. Delete again to finish.')).toBeInTheDocument()
  cleanup()

  server({ 'DELETE /api/v1/admin/movies/m1': refuse('files_not_writable', 'ro') })
  mount(<Host />)
  await waitFor(() => expect(footButton('Delete')).toBeEnabled())
  fireEvent.click(footButton('Delete'))
  expect(await screen.findByText(/^Couldn't delete "Night Train"\. kownip cannot write to the library folder/)).toBeInTheDocument()
})

/* ---- phone width ---- */

const DIALOGS: Array<[string, () => ReactNode]> = [
  ['Manage Episodes', () => <ManageFilesDialog title={SERIES} onClose={vi.fn()} onDeleteTitle={vi.fn()} />],
  ['History', () => <HistoryDialog title={SERIES} onClose={vi.fn()} />],
  ['Edit', () => <EditTitleDialog title={MOVIE} onClose={vi.fn()} />],
  ['Delete Movie', () => <DeleteTitleDialog title={MOVIE} onClose={vi.fn()} onDeleted={vi.fn()} />],
]

test.each(DIALOGS)('%s is a centred modal on a wide screen and a bottom drawer with a grab bar at phone width', async (name, dialog) => {
  server()
  mount(dialog())
  const wide = await screen.findByRole('dialog', { name })
  expect(wide.querySelector('.drawer')).toHaveClass('drawer-modal')
  cleanup()

  phoneWidth()
  server()
  mount(dialog())
  const sheet = (await screen.findByRole('dialog', { name })).querySelector('.drawer')!
  expect(sheet).toHaveClass('drawer-bottom')
  expect(sheet).not.toHaveClass('drawer-modal')
  expect(sheet.querySelector('.drawer-grab')).toBeTruthy()
})

test('without acquisition Edit keeps the fields about the files, History marks nothing as failed, and files show no Usenet health', async () => {
  const moss = server({ 'GET /api/v1/admin/movies/m1/files': [200, { items: [streamed(health('healthy'))] }] })
  const plain = () => new QueryClient({ defaultOptions: { queries: { retry: false } } })
  mount(<EditTitleDialog title={SERIES} onClose={vi.fn()} />, plain)
  expect(await screen.findByRole('button', { name: /^Episode numbering/ })).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: /^Series type/ })).toBeNull()
  expect(screen.queryByRole('switch', { name: 'Monitored' })).toBeNull()
  expect(screen.queryByRole('button', { name: /^(Quality profile|Monitor new seasons)/ })).toBeNull()
  expect(screen.queryByLabelText('Tags')).toBeNull()
  cleanup()
  mount(<HistoryDialog title={SERIES} onClose={vi.fn()} />, plain)
  expect(await screen.findByText('Ashfall.S01E01.1080p-GRP')).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Mark failed' })).toBeNull()
  cleanup()
  mount(<ManageFilesDialog title={MOVIE} onClose={vi.fn()} onDeleteTitle={vi.fn()} />, plain)
  expect(await screen.findByRole('button', { name: /^Edit/ })).toBeInTheDocument()
  expect(screen.queryByText('Healthy')).toBeNull()
  expect(screen.queryByText(/Score/)).toBeNull()
  expect(screen.queryByRole('button', { name: /^Check now/ })).toBeNull()
  expect(moss.calls.map((c) => c.path).filter((path) => /tags|quality-profiles|acquisition/.test(path))).toEqual([])
})
