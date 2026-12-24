import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'
import { acquisitionClient } from '../../testAcquisition'
import { accountRoles, sameAccountElsewhere, sharedAccountHint, speedPoints, torrentsText } from './downloader/downloaderModel'
import { freeName } from './downloader/CreateDownloaderModal'
import type { DownloadClient } from '../api/queries/downloadClients'

const T = '2026-01-01T00:00:00Z'
type Row = Record<string, unknown>

const account = (over: Row = {}): Row => ({
  id: 'a1', name: 'Newshosting', host: 'news.example', port: 563, use_tls: true, username: 'me', password_set: true, connections: 50, priority: 0, enabled: true, ...over,
})

/** A built-in client as moss answers it: the fields of its kind and mode, and no others. */
const downloader = (over: Row = {}): Row => ({
  id: 'd1', name: 'Usenet download', kind: 'usenet', protocol: 'usenet', host: '', port: 0, use_tls: false, url_base: '', username: '', secret_set: false,
  secret_problem: null, category: 'kownip', priority: 1, enabled: true, remove_completed: true, remove_failed: true, watch_folder: '', completed_folder: '',
  on_import_failure: 'wait', redownload_failed: true, tags: [], seed_ratio: null, seed_minutes: null, created_at: T, updated_at: T,
  mode: 'download', accounts: [account()], verify: 'header', speed_limit_bytes_per_second: null, paused: false, resume_at: null, ...over,
})

const onDemand = (over: Row = {}): Row => {
  const base = downloader({ id: 'd2', name: 'Usenet on demand', mode: 'on_demand', accounts: [account({ id: 'a9', idle_connections: 2 })], repair: 'on', on_unhealthy: 'research', ...over })
  delete base.speed_limit_bytes_per_second
  delete base.paused
  delete base.resume_at
  return base
}

const torrent = (over: Row = {}): Row => {
  const base = downloader({ id: 't1', name: 'Torrent download', kind: 'torrent', protocol: 'torrent', ...over })
  delete base.accounts
  delete base.verify
  return base
}

const external = (over: Row = {}): Row => ({ ...downloader({ id: 'x1', name: 'SAB', kind: 'sabnzbd', host: 'sab.lan', port: 8080, secret_set: true }), ...over, mode: undefined, accounts: undefined })

const accountState = (over: Row = {}): Row => ({
  id: 'a1', name: 'Newshosting', host: 'news.example', port: 563, tls: true, username: 'me', priority: 0, state: 'connected',
  connections: { open: 20, busy: 12, connecting: 0, limit: 50 }, rate_bytes_per_second: 12_400_000, articles: { ok: 1200, missing: 0, failed: 0 }, bytes: 4_000_000_000,
  error: null, error_at: null, ...over,
})

const usenetLive = (over: Row = {}): Row => ({
  kind: 'usenet', client_id: 'd1', mode: 'download', paused: false, resume_at: null, speed_limit_bytes_per_second: null, rate_bytes_per_second: 12_400_000,
  rate_history: [0, 5e6, 12e6], remaining_bytes: 4_600_000_000, eta_seconds: 720, working_folder: '/data/usenet', free_bytes: 200_000_000_000,
  activity: { streams: 0, downloads: 1 }, streams: [], cache: { used_bytes: 0, capacity_bytes: 1_000_000_000, hits: 0, misses: 0, disk: { state: 'on', used_bytes: 0, capacity_bytes: 8_000_000_000, hits: 0 } }, accounts: [accountState()],
  jobs: [{ id: 'j1', client_id: 'd1', grab_id: 'g1', outside: false, name: 'Some.Show.S01E01', category: 'kownip', state: 'downloading', step: null, step_percent: null, total_bytes: 2e9,
    remaining_bytes: 5e8, rate_bytes_per_second: 12_400_000, eta_seconds: 90, articles: { done: 1200, missing: 0 }, message: null, added_at: T, finished_at: null }],
  warnings: [], ...over,
})

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString()
const stream = (over: Row = {}): Row => ({ file_id: 'f1', name: 'Some.Film.2024.mkv', opened_at: ago(5), bytes_read: 1_200_000_000, rate_bytes_per_second: 0, readers: 1, ...over })

const onDemandLive = (over: Row = {}): Row => {
  const streams = [stream({ name: 'Old.Idle.mkv', opened_at: ago(40) }), stream({ file_id: 'f2', name: 'Reading.Now.mkv', opened_at: ago(12), rate_bytes_per_second: 3_100_000, readers: 3 }), stream({ file_id: 'f3' })]
  const base = usenetLive({ client_id: 'd2', mode: 'on_demand', activity: { streams: 1, downloads: 0 }, streams, jobs: [], accounts: [accountState({ id: 'a9' })], ...over })
  delete base.paused
  delete base.resume_at
  delete base.speed_limit_bytes_per_second
  return base
}

const torrentLive = (over: Row = {}): Row => ({ kind: 'torrent', client_id: 't1', mode: 'download', paused: false, resume_at: null, speed_limit_bytes_per_second: null, rate_bytes_per_second: 0, upload_bytes_per_second: 0, torrents: [], ...over })

const summary = (over: Row = {}): Row => ({
  client_id: 'd1', kind: 'usenet', mode: 'download', state: 'downloading', rate_bytes_per_second: 12_400_000, queue: 3, streams: 0,
  connections: { open: 20, busy: 12, limit: 50 }, error: null, ...over,
})

/** moss's clients, the downloaders' live state, their pause and the tests, in memory. A PUT keeps what it was sent. */
function fakeServer(opts: { clients?: Row[]; summaries?: Row[]; live?: Record<string, Row>; test?: Row; removeJob?: () => Response | undefined } = {}) {
  const calls: { method: string; path: string; body: Row }[] = []
  let clients = opts.clients ?? [downloader(), external()]
  const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
  const fetcher = vi.fn(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) as Row : {}
    calls.push({ method, path, body })
    const one = path.match(/^\/api\/v1\/admin\/download-clients\/([^/]+)(\/[a-z-]+)?$/)
    if (path === '/api/v1/admin/download-clients' && method === 'GET') return json(200, { items: clients })
    if (path === '/api/v1/admin/download-clients' && method === 'POST') {
      const made = { ...downloader(), ...body, id: 'new1' }
      clients = [...clients, made]
      return json(201, made)
    }
    if (path === '/api/v1/admin/downloaders') return json(200, { items: opts.summaries ?? [summary()] })
    if (path === '/api/v1/admin/download-client-tests') return json(200, opts.test ?? { ok: true, version: 'news 1.0' })
    if (one && one[2] === '/live') return opts.live?.[one[1]!] ? json(200, opts.live[one[1]!]) : json(404, { error: { code: 'not_found', message: 'no client' } })
    if (path.includes('/jobs/') && method === 'DELETE') return opts.removeJob?.() ?? new Response(null, { status: 204 })
    if (one && one[2] === '/pause') return json(200, { paused: method === 'PUT', resume_at: null })
    if (one && one[2] === '/dependents') return json(200, { files: 0, episodes: 0, movies: 0, open_grabs: 0 })
    if (one && !one[2] && method === 'PUT') {
      clients = clients.map((c) => (c.id === one[1] ? { ...c, ...body } : c))
      return json(200, clients.find((c) => c.id === one[1]))
    }
    if (path === '/api/v1/admin/download-queue') return json(200, { items: [] })
    return json(404, { error: { code: 'not_found', message: `no route ${method} ${path}` } })
  })
  return { fetcher, sent: (method: string, path: string) => calls.filter((c) => c.method === method && c.path === path) }
}

let fake: ReturnType<typeof fakeServer>
const use = (next: ReturnType<typeof fakeServer>) => { fake = next; vi.stubGlobal('fetch', next.fetcher) }
beforeEach(() => { localStorage.clear(); use(fakeServer()) })
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function renderPage(path: string) {
  return render(
    <QueryClientProvider client={acquisitionClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={[adminPath(path)]}>
          <PagesMount />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

const LIVE = { d1: usenetLive(), d2: onDemandLive(), t1: torrentLive() }

/** The rows of the Clients list, in order. */
const clientRows = async () => within(await screen.findByRole('list', { name: 'Download clients' })).getAllByRole('listitem')
const chips = (row: HTMLElement) => [...row.querySelectorAll('.card-chip')].map((chip) => chip.textContent)

describe('the Clients list', () => {
  test('lists every client in one list, the built-in downloaders first; a row opens its page, an external row its dialog', async () => {
    use(fakeServer({ clients: [external(), onDemand({ name: 'Usenet streams' }), downloader()], summaries: [summary(), summary({ client_id: 'd2', mode: 'on_demand', state: 'streaming', streams: 2, rate_bytes_per_second: 0 })], live: LIVE }))
    renderPage('/download/clients')
    const rows = await clientRows()
    expect(rows.map((r) => within(r).getByRole(r.querySelector('a') ? 'link' : 'button', { name: /^(Open|Edit) / }).getAttribute('aria-label')))
      .toEqual(['Open Usenet download', 'Open Usenet streams', 'Edit SAB'])
    expect(await within(rows[0]!).findByText('12.4 MB/s · 3 jobs in the queue · 12 of 50 connections in use')).toBeTruthy()
    // Every row names its engine; a built-in one also says its mode.
    expect(rows.map((r) => r.querySelector('.client-row-kind')!.textContent)).toEqual(['kownip downloader · Usenet download', 'kownip downloader · Usenet on demand', 'SABnzbd'])
    expect(within(rows[1]!).getByText('Streaming')).toBeTruthy()
    expect(within(rows[1]!).getByText('2 streams · 12 of 50 connections in use')).toBeTruthy()
    expect(screen.queryByRole('heading', { name: /Built-in|External|Add a client/ })).toBeNull()

    fireEvent.click(within(rows[2]!).getByRole('button', { name: 'Edit SAB' }))
    expect(await screen.findByRole('dialog', { name: 'Edit SAB' })).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))

    fireEvent.click(within(rows[0]!).getByRole('link'))
    const title = await screen.findByRole('heading', { level: 1, name: 'Usenet download' })
    expect(within(title.parentElement!).getByRole('link', { name: 'Clients' })).toBeTruthy()
  })

  test('a row shows its state as a pill and its facts as chips', async () => {
    const warning = { at: T, level: 'warning', account: 'a1', job: null, text: 'Slow', repeats: 1 }
    use(fakeServer({
      clients: [
        downloader({ accounts: [account(), account({ id: 'a2', name: 'Backup', priority: 1 })] }),
        external({ path_mappings: [{ remote_path: '/data', local_path: '/mnt/data' }, { remote_path: '/dl', local_path: '/mnt/dl' }] }),
        external({ id: 'x2', name: 'Qbit', kind: 'qbittorrent', protocol: 'torrent', host: 'qbit.lan', port: 8081, priority: 3, secret_problem: 'secret_unreadable' }),
      ],
      live: { d1: usenetLive({ warnings: [warning, { ...warning, text: 'Slower' }], accounts: [accountState(), accountState({ id: 'a2', state: 'error', error: 'Login refused' })] }) },
    }))
    renderPage('/download/clients')
    const [usenet, qbit, sab] = await clientRows()
    // The live state of a built-in Usenet downloader adds its warnings and the accounts that cannot connect.
    expect(within(usenet!).getByText('Downloading')).toBeTruthy()
    await waitFor(() => expect(chips(usenet!)).toEqual(['Usenet', 'Priority 1', 'Category kownip', '2 accounts', '2 warnings', "1 account can't connect"]))
    expect(usenet!.querySelector('[data-kind="warning"]')!.textContent).toBe('2 warnings')

    expect(within(sab!).getByText('Enabled')).toBeTruthy()
    expect(chips(sab!)).toEqual(['Usenet', 'Priority 1', 'Category kownip', 'sab.lan:8080', '2 path mappings'])
    expect(within(sab!).getByRole('button', { name: 'Queue of SAB' })).toBeTruthy()

    // A saved password that does not open is a warning pill, with what to do under the row.
    expect(within(qbit!).getByText("Can't read password")).toBeTruthy()
    expect(within(qbit!).getByText("The saved password or key can't be read. Enter it again.")).toBeTruthy()
    expect(chips(qbit!)).toEqual(['Torrents', 'Priority 3', 'Category kownip', 'qbit.lan:8081'])
  })

  test('a paused downloader, one that cannot work, and a disabled client say so', async () => {
    use(fakeServer({
      clients: [downloader(), downloader({ id: 'd3', name: 'Broken' }), downloader({ id: 'd4', name: 'Spare', enabled: false }), external({ enabled: false })],
      summaries: [summary({ state: 'paused', rate_bytes_per_second: 0 }), summary({ client_id: 'd3', state: 'error', error: 'No enabled account answers.' }), summary({ client_id: 'd4', state: 'idle' })],
    }))
    renderPage('/download/clients')
    const [broken, spare, paused, sab] = await clientRows()
    expect(await within(paused!).findByText('Paused')).toBeTruthy()
    expect(within(broken!).getByText("Can't work")).toBeTruthy()
    expect(within(broken!).getByText('No enabled account answers.')).toBeTruthy()
    expect(broken).toHaveAttribute('data-state', 'error')
    for (const row of [spare!, sab!]) {
      expect(within(row).getByText('Disabled')).toBeTruthy()
      expect(row).toHaveAttribute('data-state', 'off')
    }
    // A disabled downloader shows no live facts.
    expect(spare!.querySelector('.client-row-live')).toBeNull()
  })

  test('Add client sits under the list and opens the engine picker', async () => {
    renderPage('/download/clients')
    const list = await screen.findByRole('list', { name: 'Download clients' })
    const add = screen.getByRole('button', { name: 'Add client' })
    expect(within(list).queryByRole('button', { name: 'Add client' })).toBeNull()
    expect(list.compareDocumentPosition(add) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    fireEvent.click(add)
    const dialog = within(await screen.findByRole('dialog', { name: 'Add Download Client' }))
    const engines = within(dialog.getByRole('radiogroup', { name: 'Engine' }))
    expect(engines.getByRole('radio', { name: 'qBittorrent' })).toBeTruthy()
    expect(engines.getByRole('radio', { name: 'Torrent download' })).toBeTruthy()
  })

  test('with no client, the page says so and offers Add client', async () => {
    use(fakeServer({ clients: [] }))
    renderPage('/download/clients')
    expect(await screen.findByText('No download clients yet. Add one to download releases.')).toBeTruthy()
    expect(screen.getByRole('button', { name: 'Add client' })).toBeTruthy()
  })

  test('the old Downloader page goes to Clients, and the menus list no Downloader', async () => {
    renderPage('/download/downloader?settings=servers&server=new')
    expect(await screen.findByRole('list', { name: 'Download clients' })).toBeTruthy()
    expect(screen.queryByRole('tab', { name: 'Downloader' })).toBeNull()
    expect(screen.queryByRole('dialog')).toBeNull()
  })
})

describe('adding a client', () => {
  const pick = async (protocol: 'Torrent' | 'Usenet', engine: string) => {
    renderPage('/download/clients')
    fireEvent.click(await screen.findByRole('button', { name: 'Add client' }))
    const dialog = within(await screen.findByRole('dialog', { name: 'Add Download Client' }))
    fireEvent.click(dialog.getByRole('radio', { name: protocol }))
    fireEvent.click(within(dialog.getByRole('radiogroup', { name: 'Engine' })).getByRole('radio', { name: engine }))
    fireEvent.click(dialog.getByRole('button', { name: 'Next' }))
  }

  test('Usenet download asks for its primary account, refuses none, and opens the new page', async () => {
    use(fakeServer({ clients: [downloader()], live: { new1: usenetLive({ client_id: 'new1' }) } }))
    await pick('Usenet', 'Usenet download')
    const dialog = within(await screen.findByRole('dialog', { name: 'Add Usenet download' }))
    // Another downloader is called Usenet download, so the new one is the next free name.
    expect(dialog.getByLabelText('Name')).toHaveProperty('value', 'Usenet download 2')
    expect(dialog.queryByLabelText('Priority')).toBeNull()
    fireEvent.click(dialog.getByRole('button', { name: 'Add' }))
    expect(await dialog.findByText("Type the host of your provider's news server.")).toBeTruthy()
    expect(fake.sent('POST', '/api/v1/admin/download-clients')).toHaveLength(0)

    fireEvent.change(dialog.getByLabelText('Host'), { target: { value: 'eu.news.example' } })
    fireEvent.change(dialog.getByLabelText('User name'), { target: { value: 'me' } })
    fireEvent.change(dialog.getByLabelText('Password'), { target: { value: 'secret' } })
    fireEvent.click(dialog.getByRole('button', { name: 'Add' }))
    await waitFor(() => expect(fake.sent('POST', '/api/v1/admin/download-clients')).toHaveLength(1))
    expect(fake.sent('POST', '/api/v1/admin/download-clients')[0]!.body).toEqual({
      name: 'Usenet download 2', kind: 'usenet', mode: 'download',
      accounts: [{ name: 'eu.news.example', host: 'eu.news.example', port: 563, use_tls: true, username: 'me', password: 'secret', connections: 8, priority: 0, enabled: true }],
    })
    expect(await screen.findByRole('heading', { level: 1, name: 'Usenet download 2' })).toBeTruthy()
  })

  test('Usenet on demand is made in on-demand mode', async () => {
    await pick('Usenet', 'Usenet on demand')
    const dialog = within(await screen.findByRole('dialog', { name: 'Add Usenet on demand' }))
    fireEvent.change(dialog.getByLabelText('Host'), { target: { value: 'news.example' } })
    fireEvent.click(dialog.getByRole('button', { name: 'Add' }))
    await waitFor(() => expect(fake.sent('POST', '/api/v1/admin/download-clients')).toHaveLength(1))
    expect(fake.sent('POST', '/api/v1/admin/download-clients')[0]!.body).toMatchObject({ kind: 'usenet', mode: 'on_demand' })
  })

  test('Torrent download needs only a name', async () => {
    await pick('Torrent', 'Torrent download')
    const dialog = within(await screen.findByRole('dialog', { name: 'Add Torrent download' }))
    expect(dialog.queryByLabelText('Host')).toBeNull()
    fireEvent.click(dialog.getByRole('button', { name: 'Add' }))
    await waitFor(() => expect(fake.sent('POST', '/api/v1/admin/download-clients')).toHaveLength(1))
    expect(fake.sent('POST', '/api/v1/admin/download-clients')[0]!.body).toEqual({ name: 'Torrent download', kind: 'torrent', mode: 'download' })
  })

  test('a second built-in torrent downloader is not offered, and the dialog says why', async () => {
    use(fakeServer({ clients: [torrent({ name: 'Seedbox' })] }))
    renderPage('/download/clients')
    fireEvent.click(await screen.findByRole('button', { name: 'Add client' }))
    const dialog = within(await screen.findByRole('dialog', { name: 'Add Download Client' }))
    const engines = within(dialog.getByRole('radiogroup', { name: 'Engine' }))
    expect(engines.getByRole('radio', { name: 'Torrent download' })).toHaveProperty('disabled', true)
    expect(engines.getByRole('radio', { name: 'Torrent on demand' })).toHaveProperty('disabled', true)
    expect(engines.getByRole('radio', { name: 'qBittorrent' })).toHaveProperty('checked', true)
    expect(dialog.getByText('kownip runs one torrent downloader, and Seedbox is it.')).toBeTruthy()
  })
})

/** The titles of the page's widgets, in order. */
const widgets = () => screen.getAllByRole('heading', { level: 2 }).map((h) => h.textContent?.replace(/\s+·/, '·'))

describe('a downloader page', () => {
  test('download mode: Pause, the speed limit and the Queue; Pause and a limit go to this downloader', async () => {
    use(fakeServer({ live: LIVE }))
    renderPage('/download/clients/d1')
    const strip = within(await screen.findByRole('region', { name: 'Downloader status' }))
    expect(document.querySelector('.dlr-kind')).toBeNull()
    // One page, no tabs. Nothing warns, so there is no Warnings widget.
    expect(screen.queryAllByRole('tab')).toEqual([])
    expect(widgets()).toEqual(['Speed· last 5 min', 'Cache and folder', 'Queue', 'Accounts'])
    expect(await screen.findByText('Some.Show.S01E01')).toBeTruthy()
    fireEvent.click(strip.getByRole('button', { name: 'Pause' }))
    await waitFor(() => expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1/pause')).toHaveLength(1))
    expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1/pause')[0]!.body).toEqual({ minutes: null })

    fireEvent.click(strip.getByRole('button', { name: /Speed limit/ }))
    fireEvent.click(await screen.findByRole('menuitemradio', { name: '10 MB/s' }))
    await waitFor(() => expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1')).toHaveLength(1))
    const body = fake.sent('PUT', '/api/v1/admin/download-clients/d1')[0]!.body
    expect(body).toMatchObject({ kind: 'usenet', mode: 'download', speed_limit_bytes_per_second: 10_000_000, verify: 'header' })
    // The accounts go back by id, without a password, so the stored ones stay; nothing of an external client goes.
    expect(body.accounts).toEqual([{ id: 'a1', name: 'Newshosting', host: 'news.example', port: 563, use_tls: true, username: 'me', connections: 50, priority: 0, enabled: true }])
    for (const key of ['host', 'port', 'use_tls', 'username', 'secret', 'repair']) expect(body).not.toHaveProperty(key)
  })

  test('the title row has the way back to Clients and the Settings button, which opens the dialog', async () => {
    use(fakeServer({ clients: [downloader()], live: LIVE }))
    renderPage('/download/clients/d1')
    const row = (await screen.findByRole('heading', { level: 1, name: 'Usenet download' })).closest('.kow-page-title')! as HTMLElement
    expect(within(row).getByRole('link', { name: 'Clients' })).toHaveAttribute('href', expect.stringMatching(/\/download\/clients$/))
    fireEvent.click(within(row).getByRole('button', { name: /Settings/ }))
    expect(await screen.findByRole('dialog')).toBeInTheDocument()
  })

  test('on demand: Streams, no Pause, no speed limit and no Queue; the article cache shows', async () => {
    use(fakeServer({ clients: [onDemand()], live: LIVE }))
    renderPage('/download/clients/d2')
    const strip = within(await screen.findByRole('region', { name: 'Downloader status' }))
    expect(screen.queryAllByRole('tab')).toEqual([])
    expect(widgets()).toEqual(['Speed· last 5 min', 'Article cache', 'Streams', 'Accounts'])
    expect(strip.queryByRole('button', { name: 'Pause' })).toBeNull()
    expect(strip.queryByText('Speed limit')).toBeNull()
    // The strip counts every open stream, also an idle one (activity counts only those reading from the provider now).
    expect(strip.getByText('3 open')).toBeTruthy()
    expect(strip.getByText('None')).toBeTruthy()
    expect(screen.getByRole('meter', { name: 'Article cache in use, memory' })).toBeTruthy()
  })

  test.each([
    ['on', 'Article cache in use, disk', undefined],
    ['off', undefined, undefined],
    ['no_space', undefined, 'Too little free space'],
    ['failed', undefined, 'Cannot use the folder. The log says why.'],
  ])('the article cache on disk, %s; what it had counts as found', async (state, meter, why) => {
    const disk = { state, used_bytes: 2_000_000_000, capacity_bytes: state === 'on' ? 8_000_000_000 : 0, hits: 30 }
    const cache = { used_bytes: 0, capacity_bytes: 1_000_000_000, hits: 60, misses: 10, disk }
    use(fakeServer({ clients: [onDemand()], live: { d2: onDemandLive({ cache }) } }))
    renderPage('/download/clients/d2')
    const fact = within((await screen.findByText('On disk')).parentElement!)
    if (meter) expect(fact.getByRole('meter', { name: meter })).toHaveAttribute('aria-valuenow', '2000000000')
    else expect(fact.getByText('Off')).toBeTruthy()
    if (why) expect(fact.getByText(why)).toBeTruthy()
    expect(screen.getByText('90%')).toBeTruthy()
    expect(screen.getByText('90 found · 10 not')).toBeTruthy()
  })

  test('Streams lists the streamed files, the one reading first, then the idle ones newest first', async () => {
    use(fakeServer({ clients: [onDemand()], live: LIVE }))
    renderPage('/download/clients/d2')
    const table = await screen.findByRole('table', { name: 'Streams' })
    const rows = within(table).getAllByRole('row').slice(1)
    expect(rows.map((r) => within(r).getAllByRole('cell').map((c) => c.textContent))).toEqual([
      ['Reading.Now.mkv · 3 readers', '12 min', '1.2 GB', '3.1 MB/s'],
      ['Some.Film.2024.mkv', '5 min', '1.2 GB', 'Idle'],
      ['Old.Idle.mkv', '40 min', '1.2 GB', 'Idle'],
    ])
    // No check runs, so there is no Checks section.
    expect(screen.queryByRole('region', { name: 'Checks' })).toBeNull()
  })

  test('Streams says when nothing plays, and the checks show under it as their own section', async () => {
    const check = { ...(usenetLive().jobs as Row[])[0]!, id: 'k1', client_id: 'd2', name: 'Arcane.S02E01', state: 'checking', step: 'Verify', step_percent: 42 }
    use(fakeServer({ clients: [onDemand()], live: { d2: onDemandLive({ streams: [], jobs: [check] }) } }))
    renderPage('/download/clients/d2')
    expect(await screen.findByText('Nothing is playing. A file that plays from this downloader shows here while a player reads it.')).toBeTruthy()
    const checks = within(screen.getByRole('region', { name: 'Checks' }))
    const row = within(checks.getByRole('table', { name: 'Checks' })).getByText('Arcane.S02E01').closest('tr')!
    // The state cell holds the whole state: the step and its percent.
    expect(row.querySelector('.dlr-state')!.textContent).toBe('Checking · Verify42%')
  })

  test('a download another app added says so and is removed after a question; one of kownip has no Remove', async () => {
    const own = (usenetLive().jobs as Row[])[0]!
    const outside = { ...own, id: 'o1', client_id: null, grab_id: null, outside: true, name: 'Sonarr.Show.S02E03', category: 'tv' }
    const live = { d1: usenetLive({ jobs: [own, outside] }) }
    let refuse = true
    const removeJob = () => {
      if (refuse) return new Response(JSON.stringify({ error: { code: 'internal', message: 'The disk is read-only.' } }), { status: 500 })
      live.d1 = usenetLive({ jobs: [own] })
      return undefined
    }
    use(fakeServer({ live, removeJob }))
    renderPage('/download/clients/d1')
    const table = within(await screen.findByRole('table', { name: 'Downloads' }))
    fireEvent.click(table.getByText('Some.Show.S01E01'))
    expect(await table.findByRole('link', { name: 'Show in Downloads' })).toBeTruthy()
    expect(table.queryByRole('button', { name: 'Remove' })).toBeNull()
    fireEvent.click(table.getByText('Sonarr.Show.S02E03'))
    expect(await table.findByText('by another app')).toBeTruthy()

    fireEvent.click(table.getByRole('button', { name: 'Remove' }))
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Remove Sonarr.Show.S02E03?' }))
    expect(dialog.getByText('Another app added this download. kownip removes it from Usenet download and deletes its files.')).toBeTruthy()
    fireEvent.click(dialog.getByRole('button', { name: 'Remove' }))
    expect((await dialog.findByRole('alert')).textContent).toBe('The disk is read-only.')
    refuse = false
    fireEvent.click(dialog.getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(screen.queryByText('Sonarr.Show.S02E03')).toBeNull())
    expect(fake.sent('DELETE', '/api/v1/admin/download-clients/d1/jobs/o1')).toHaveLength(2)
    expect(table.getByText('Some.Show.S01E01')).toBeTruthy()
  })

  test('torrent on demand: the Torrents, and no Pause', async () => {
    use(fakeServer({ clients: [torrent({ mode: 'on_demand', speed_limit_bytes_per_second: undefined, paused: undefined })], live: { t1: torrentLive({ mode: 'on_demand', paused: undefined, speed_limit_bytes_per_second: undefined }) } }))
    renderPage('/download/clients/t1')
    const strip = within(await screen.findByRole('region', { name: 'Downloader status' }))
    expect(widgets()).toEqual(['Torrents'])
    expect(strip.queryByRole('button', { name: 'Pause' })).toBeNull()
  })

  test('the accounts show in priority order with their roles, and the warnings name their account', async () => {
    const live = usenetLive({
      accounts: [accountState({ id: 'b', name: 'Backup', priority: 1 }), accountState({ id: 'a', name: 'Main', priority: 0 }), accountState({ id: 'c', name: 'Block', priority: 1 })],
      warnings: [{ at: T, level: 'warning', account: 'b', job: 'j1', text: 'Article missing', repeats: 1 }],
    })
    use(fakeServer({ live: { d1: live } }))
    renderPage('/download/clients/d1')
    const cards = within(await screen.findByRole('list', { name: 'Accounts' })).getAllByRole('listitem')
    expect(cards.map((c) => within(c).getByRole('heading').textContent)).toEqual(['Main', 'Backup', 'Block'])
    expect(within(cards[0]!).getByText('Primary')).toBeTruthy()
    expect(within(cards[1]!).getByText('Fallback 1')).toBeTruthy()
    expect(within(cards[1]!).getByText('Shares load with Block')).toBeTruthy()
    expect(widgets()[0]).toBe('Warnings')
    expect(within(screen.getByRole('region', { name: 'Warnings' })).getByText('Backup · Some.Show.S01E01')).toBeTruthy()
  })

  test('an external client has no page: its address goes to Clients', async () => {
    renderPage('/download/clients/x1')
    expect(await screen.findByRole('list', { name: 'Download clients' })).toBeTruthy()
  })
})

describe('the settings of a downloader', () => {
  test('download mode: General has the speed limit, the rail has Downloads and no Streaming', async () => {
    use(fakeServer({ live: LIVE }))
    renderPage('/download/clients/d1?settings=general')
    const dialog = within(await screen.findByRole('dialog', { name: 'Usenet download settings' }))
    expect(dialog.getAllByRole('tab').map((t) => t.textContent?.replace(/\d+$/, ''))).toEqual(['General', 'Accounts', 'Downloads', 'Routing'])
    expect(dialog.getByRole('switch', { name: 'Limit the download speed' })).toBeTruthy()
    expect(dialog.queryByText('Connections kept open')).toBeNull()
  })

  test('on demand: Streaming in place of Downloads, no speed limit; a link to a section it lacks opens General', async () => {
    use(fakeServer({ clients: [onDemand()], live: LIVE }))
    renderPage('/download/clients/d2?settings=downloads')
    const dialog = within(await screen.findByRole('dialog', { name: 'Usenet on demand settings' }))
    expect(dialog.getAllByRole('tab').map((t) => t.textContent?.replace(/\d+$/, ''))).toEqual(['General', 'Accounts', 'Streaming', 'Routing'])
    expect(dialog.getByRole('tab', { name: 'General' })).toHaveAttribute('aria-selected', 'true')
    expect(dialog.queryByRole('switch', { name: 'Limit the download speed' })).toBeNull()
    fireEvent.click(dialog.getByRole('tab', { name: 'Streaming' }))
    expect(await dialog.findByRole('switch', { name: 'Repair with PAR2' })).toBeTruthy()
    expect(dialog.getByLabelText('Newshosting')).toHaveProperty('value', '2')
  })

  test('download mode: Downloads sets how many grabs are active at once', async () => {
    const fake = fakeServer({ live: LIVE, clients: [downloader({ active_jobs: '3' })] })
    use(fake)
    renderPage('/download/clients/d1?settings=downloads')
    const dialog = within(await screen.findByRole('dialog', { name: 'Usenet download settings' }))
    const jobs = dialog.getByRole('combobox', { name: 'Active jobs' })
    expect(jobs).toHaveValue('3')
    expect([...(jobs as HTMLSelectElement).options].map((o) => o.value)).toEqual(['1', '2', '3', '4', 'all'])
    fireEvent.change(jobs, { target: { value: 'all' } })
    fireEvent.click(dialog.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1')).toHaveLength(1))
    expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1')[0]!.body).toMatchObject({ active_jobs: 'all', verify: 'header' })
  })

  test('saving General sends the whole downloader with the new name and limit', async () => {
    use(fakeServer({ live: LIVE }))
    renderPage('/download/clients/d1?settings=general')
    const dialog = within(await screen.findByRole('dialog', { name: 'Usenet download settings' }))
    fireEvent.change(dialog.getByLabelText('Name'), { target: { value: 'Main' } })
    fireEvent.click(dialog.getByRole('switch', { name: 'Limit the download speed' }))
    fireEvent.change(dialog.getByLabelText('Speed limit'), { target: { value: '2.5' } })
    fireEvent.click(dialog.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1')).toHaveLength(1))
    expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1')[0]!.body).toMatchObject({ name: 'Main', speed_limit_bytes_per_second: 2_500_000, accounts: [{ id: 'a1' }] })
  })

  test('the accounts list by priority as Primary and Fallback, with who shares the load and who else uses the account', async () => {
    const accounts = [account({ id: 'b', name: 'Backup', host: 'b.example', priority: 2 }), account({ id: 'a', name: 'Main', priority: 0 }), account({ id: 'c', name: 'Block', host: 'c.example', priority: 2 })]
    use(fakeServer({
      clients: [downloader({ accounts }), onDemand({ name: 'Streams', accounts: [account({ id: 'z', host: 'NEWS.example', connections: 40, idle_connections: 2 })] })],
      live: LIVE,
    }))
    renderPage('/download/clients/d1?settings=accounts')
    // The page behind the dialog lists the accounts too.
    const dialog = within(await screen.findByRole('dialog', { name: 'Usenet download settings' }))
    const list = within(await dialog.findByRole('list', { name: 'Accounts' }))
    const rows = list.getAllByRole('button', { name: /^Edit / })
    expect(rows.map((r) => r.getAttribute('aria-label'))).toEqual(['Edit Main', 'Edit Backup', 'Edit Block'])
    expect(within(rows[0]!).getByText('Primary')).toBeTruthy()
    expect(within(rows[1]!).getByText('Fallback 1')).toBeTruthy()
    expect(within(rows[1]!).getByText(/Shares load with Block/)).toBeTruthy()
    expect(within(rows[0]!).getByText("Also used by Streams with 40 connections. Your provider's plan must cover both.")).toBeTruthy()
    expect(within(rows[1]!).queryByText(/Also used by/)).toBeNull()
  })

  test('?account=<id> opens that account; a save sends the whole list with it changed', async () => {
    const accounts = [account(), account({ id: 'a2', name: 'Fallback', host: 'f.example', priority: 1 })]
    use(fakeServer({ clients: [downloader({ accounts })], live: LIVE }))
    renderPage('/download/clients/d1?settings=accounts&account=a2')
    const form = within(await screen.findByRole('form', { name: 'Edit Fallback' }))
    expect(form.getByLabelText('Host')).toHaveProperty('value', 'f.example')
    expect(form.getByRole('switch', { name: 'Use TLS' })).toBeTruthy()
    fireEvent.change(form.getByLabelText('Connections'), { target: { value: '20' } })
    fireEvent.click(screen.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1')).toHaveLength(1))
    expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1')[0]!.body.accounts).toEqual([
      { id: 'a1', name: 'Newshosting', host: 'news.example', port: 563, use_tls: true, username: 'me', connections: 50, priority: 0, enabled: true },
      { id: 'a2', name: 'Fallback', host: 'f.example', port: 563, use_tls: true, username: 'me', connections: 20, priority: 1, enabled: true },
    ])
  })

  test('the way back over an account returns to the list', async () => {
    use(fakeServer({ clients: [downloader({ accounts: [account(), account({ id: 'a2', name: 'Block', priority: 1 })] })], live: LIVE }))
    renderPage('/download/clients/d1?settings=accounts&account=a2')
    const dialog = within(await screen.findByRole('dialog'))
    await dialog.findByRole('button', { name: 'Accounts' })
    expect(dialog.queryByRole('list', { name: 'Accounts' })).toBeNull()
    fireEvent.click(dialog.getByRole('button', { name: 'Accounts' }))
    expect(await dialog.findByRole('list', { name: 'Accounts' })).toBeInTheDocument()
  })

  test('removing one of two accounts asks nothing: a Usenet provider is left', async () => {
    const two = downloader({ accounts: [...(downloader().accounts as Row[]), { ...(downloader().accounts as Row[])[0]!, id: 'a2', name: 'Fill', priority: 1 }] })
    use(fakeServer({ clients: [two], live: LIVE }))
    renderPage('/download/clients/d1?settings=accounts&account=a2')
    await screen.findByRole('form', { name: 'Edit Fill' })
    fireEvent.click(screen.getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1')).toHaveLength(1))
    expect(fake.sent('GET', '/api/v1/admin/download-clients/d1/dependents')).toEqual([])
    expect(screen.queryByRole('alertdialog')).toBeNull()
  })

  test('?account=new adds a fallback after the last account; the only account cannot be removed', async () => {
    use(fakeServer({ live: LIVE }))
    renderPage('/download/clients/d1?settings=accounts&account=new')
    const form = within(await screen.findByRole('form', { name: 'Add an account' }))
    expect(form.getByLabelText('Priority')).toHaveProperty('value', '1')
    fireEvent.change(form.getByLabelText('Host'), { target: { value: 'fill.example' } })
    fireEvent.click(screen.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1')).toHaveLength(1))
    const sent = fake.sent('PUT', '/api/v1/admin/download-clients/d1')[0]!.body.accounts as Row[]
    expect(sent).toHaveLength(2)
    expect(sent[1]).toEqual({ name: 'fill.example', host: 'fill.example', port: 563, use_tls: true, username: '', password: '', connections: 8, priority: 1, enabled: true })

    cleanup()
    use(fakeServer({ live: LIVE }))
    renderPage('/download/clients/d1?settings=accounts&account=a1')
    await screen.findByRole('form', { name: 'Edit Newshosting' })
    expect(screen.getByRole('button', { name: 'Remove' })).toHaveProperty('disabled', true)
  })

  test('on a phone, Remove is under the fields and the footer keeps Test, Cancel and Save', async () => {
    const accounts = [account(), account({ id: 'a2', name: 'Eweka', host: 'news.eweka.nl', priority: 1 })]
    use(fakeServer({ clients: [downloader({ accounts })], live: LIVE }))
    renderPage('/download/clients/d1?settings=accounts&account=a2')
    await screen.findByRole('form', { name: 'Edit Eweka' })
    expect(screen.getByRole('button', { name: 'Remove' }).closest('form')).toBeNull()
    cleanup()

    vi.stubGlobal('matchMedia', (query: string) => ({ matches: query === '(max-width: 760px)', media: query, addEventListener: () => {}, removeEventListener: () => {} }))
    use(fakeServer({ clients: [downloader({ accounts })], live: LIVE }))
    renderPage('/download/clients/d1?settings=accounts&account=a2')
    const form = within(await screen.findByRole('form', { name: 'Edit Eweka' }))
    const remove = form.getByRole('button', { name: 'Remove' })
    expect(remove).toHaveProperty('disabled', false)
    const footer = screen.getByRole('button', { name: 'Save' }).parentElement!
    expect(within(footer).getAllByRole('button').map((b) => b.textContent)).toEqual(['Test', 'Cancel', 'Save'])
    fireEvent.click(remove)
    await waitFor(() => expect(fake.sent('PUT', '/api/v1/admin/download-clients/d1')).toHaveLength(1))
    expect((fake.sent('PUT', '/api/v1/admin/download-clients/d1')[0]!.body.accounts as Row[]).map((a) => a.id)).toEqual(['a1'])
  })

  test('Test sends the downloader with the one account, by id, so the saved password is used', async () => {
    use(fakeServer({ live: LIVE }))
    renderPage('/download/clients/d1?settings=accounts')
    fireEvent.click(await screen.findByRole('button', { name: 'Test Newshosting' }))
    expect(await screen.findByText('Connected. Version news 1.0.')).toBeTruthy()
    const body = fake.sent('POST', '/api/v1/admin/download-client-tests')[0]!.body
    expect(body).toMatchObject({ id: 'd1', kind: 'usenet', accounts: [{ id: 'a1', host: 'news.example' }] })
    expect((body.accounts as Row[])[0]).not.toHaveProperty('password')
  })
})

describe('the Download queue', () => {
  test('a download of a built-in client links to its job on that downloader\'s page; others do not', async () => {
    const entry = { id: 'q1', client_id: 'd1', client_name: 'Usenet download', client_item_id: 'nzo/1', protocol: 'usenet', indexer_id: 'i1', release_title: 'Built.In.Release', guid: 'q1',
      info_hash: null, size: 1e9, quality: 'webdl-1080p', quality_name: 'WEBDL-1080p', custom_formats: [], languages: [], target: null, state: 'downloading', message: null,
      created_at: T, updated_at: T, can_pause: false, live: { status: 'downloading', total_bytes: 2e9, remaining_bytes: 5e8, eta_seconds: 60, message: null, seeding: false }, client_error: null }
    const base = fakeServer()
    const inner = base.fetcher.getMockImplementation()!
    base.fetcher.mockImplementation(async (url: string, init?: RequestInit) => {
      if (url.split('?')[0] === '/api/v1/admin/download-queue') return new Response(JSON.stringify({ items: [entry, { ...entry, id: 'q2', client_id: 'x1', client_name: 'SAB', release_title: 'Other.Release', client_item_id: 'x' }] }), { status: 200 })
      return inner(url, init)
    })
    use(base)
    renderPage('/download')
    const table = await screen.findByRole('table', { name: 'Queue' })
    const link = await within(table).findByRole('link', { name: 'Details of Built.In.Release in Usenet download' })
    expect(link.getAttribute('href')).toContain('/download/clients/d1?job=nzo%2F1')
    expect(within(table).queryByRole('link', { name: /Details of Other\.Release/ })).toBeNull()
  })
})

describe('the words', () => {
  test('the speed chart: 5 seconds a point, oldest first, the last one is now', () => {
    const points = speedPoints([...Array<number>(60).fill(0), 10, 20, 30, 40, 50])
    expect(points).toHaveLength(13)
    expect(points[0]).toEqual({ ago: 60, label: '-1:00', long: '1:00 ago', rate: 0 })
    expect(points.at(-1)).toEqual({ ago: 0, label: 'Now', long: 'Now', rate: 30 })
    expect(speedPoints([])).toEqual([])
  })

  test('the torrents by state, without the states that hold none', () => {
    expect(torrentsText([{ state: 'seeding' }])).toBe('1 torrent · 1 seeding')
    expect(torrentsText([{ state: 'seeding' }, { state: 'downloading' }, { state: 'checking' }])).toBe('3 torrents · 1 downloading · 1 seeding')
  })

  test('roles: the lowest number is the primary, each higher number the next fallback, equal numbers share', () => {
    const roles = accountRoles([{ name: 'C', priority: 5 }, { name: 'A', priority: 0 }, { name: 'B', priority: 5 }, { name: 'D', priority: 9 }])
    expect(roles.map((r) => [r.account.name, r.role, r.shares])).toEqual([['A', 'Primary', []], ['C', 'Fallback 1', ['B']], ['B', 'Fallback 1', ['C']], ['D', 'Fallback 2', []]])
  })

  test('the shared-account hint counts only enabled accounts of other enabled Usenet downloaders with the same host and user', () => {
    const mk = (id: string, name: string, enabled: boolean, accounts: Row[]) => downloader({ id, name, enabled, accounts }) as unknown as DownloadClient
    const clients = [
      mk('self', 'Self', true, [account()]),
      mk('o1', 'Other', true, [account({ host: 'News.Example ', connections: 30 }), account({ id: 'x', connections: 5, enabled: false })]),
      mk('o2', 'Off', false, [account()]),
      mk('o3', 'Elsewhere', true, [account({ username: 'you' })]),
    ]
    const uses = sameAccountElsewhere({ host: 'news.example', username: 'me' }, 'self', clients)
    expect(uses).toEqual([{ name: 'Other', connections: 30 }])
    expect(sharedAccountHint(uses)).toBe("Also used by Other with 30 connections. Your provider's plan must cover both.")
    expect(sharedAccountHint([{ name: 'A', connections: 1 }, { name: 'B', connections: 2 }])).toBe("Also used by A with 1 connection and B with 2 connections. Your provider's plan must cover all of them.")
    expect(sharedAccountHint([])).toBeNull()
  })

  test('a new downloader takes the first free name', () => {
    expect(freeName('Torrent download', [])).toBe('Torrent download')
    expect(freeName('Usenet download', [{ name: 'usenet download' }, { name: 'Usenet download 2' }])).toBe('Usenet download 3')
  })
})
