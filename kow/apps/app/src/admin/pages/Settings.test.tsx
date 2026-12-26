import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'
import { ToastProvider } from '@kow/shared'
import { acquisitionClient } from '../../testAcquisition'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

const setting = (over: Record<string, unknown>) => ({
  type: 'integer', source: 'default', writable: true, restart_required: false, description: 'A setting.', ...over,
})
let items: Record<string, unknown>[]

beforeEach(() => {
  localStorage.clear()
  items = [
    setting({ key: 'KOWNIP_JOBS_WORKERS', value: 2, default: 2, minimum: 0, description: 'Background tasks that run at once; zero selects automatically.' }),
    setting({ key: 'KOWNIP_SERVER_LOG_LEVEL', type: 'enum', value: 'info', default: 'info', options: ['debug', 'info', 'warn', 'error'] }),
    setting({ key: 'KOWNIP_SERVER_DATA_DIR', type: 'path', value: 'data', writable: false }),
    setting({ key: 'KOWNIP_METADATA_TMDB_API_KEY', type: 'secret', set: true, writable: false }),
    setting({ key: 'KOWNIP_METADATA_LANGUAGE', type: 'string', value: 'en-US', writable: false }),
    setting({ key: 'KOWNIP_METADATA_COUNTRY', type: 'string', value: 'US', writable: false }),
    setting({ key: 'KOWNIP_NEW_THING', type: 'string', value: 'x' }),
    setting({ key: 'KOWNIP_TRANSCODE_MAX_CONVERSIONS', value: 0, default: 0, minimum: -1, automatic: 2, advanced: false }),
    setting({ key: 'KOWNIP_TRANSCODE_SEGMENT_DURATION_MS', value: 6000 }),
    setting({ key: 'KOWNIP_PLAYBACK_LINK_TTL', type: 'duration', value: '6h' }),
    setting({ key: 'KOWNIP_PLAYBACK_AUDIO_DEFAULT_LANGUAGE', type: 'string', value: 'none' }),
    setting({ key: 'KOWNIP_PLAYBACK_SUBTITLE_DEFAULT_LANGUAGE', type: 'string', value: 'none' }),
    setting({ key: 'KOWNIP_PLAYBACK_RESUME_MAX_PERCENT', value: 90 }),
    setting({ key: 'KOWNIP_LIBRARIES_DEFAULT_SCAN_SCHEDULE', type: 'string', value: 'manual', advanced: false }),
    setting({ key: 'KOWNIP_SEARCH_ONLINE_FOR_USERS', type: 'enum', value: 'false', options: ['false', 'true'], advanced: false }),
    setting({ key: 'KOWNIP_ACCOUNTS_COOKIE_SECURE', type: 'string', value: 'true', writable: false }),
  ]
})

function mount(handler: (url: string, init?: RequestInit) => Response, path = '/settings') {
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => handler(String(url), init)))
  const client = acquisitionClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <ToastProvider>
        <MemoryRouter initialEntries={[adminPath(path)]}>
          <PagesMount />
        </MemoryRouter>
      </ToastProvider>
    </QueryClientProvider>,
  )
}


test("moss's reason for refusing a value is shown on the row", async () => {
  localStorage.setItem('kow.settings.advanced', '1')
  mount((_url, init) =>
    init?.method === 'PATCH'
      ? json({ error: { code: 'invalid_value', message: 'no', details: { key: 'KOWNIP_JOBS_WORKERS', reason: 'too many for this disk' } } }, 400)
      : json({ items }),
    '/jobs/settings',
  )
  const input = await screen.findByRole('textbox', { name: 'Background Workers' })
  fireEvent.change(input, { target: { value: '9' } })
  fireEvent.blur(input)
  expect(await screen.findByText('Too many for this disk.')).toBeTruthy()
})

const proxies = (over: Record<string, unknown> = {}) => setting({
  key: 'KOWNIP_SERVER_TRUSTED_PROXIES', type: 'string', value: '127.0.0.0/8, ::1', default: '127.0.0.0/8, ::1', advanced: false, ...over,
})

test('the metrics token is a write-only secret in the Server section', async () => {
  localStorage.setItem('kow.settings.advanced', '1')
  const help = 'A Prometheus server on another computer sends this token to read /metrics. Leave empty to allow only admins and this computer.'
  items.push(setting({ key: 'KOWNIP_METRICS_TOKEN', type: 'secret', set: false, description: help }))
  let patched: unknown
  mount((_url, init) => {
    if (init?.method === 'PATCH') patched = JSON.parse(String(init.body))
    return json({ items })
  })
  const server = (await screen.findByRole('heading', { name: 'Server' })).closest('section')!
  expect(within(server).getByText('Metrics Token')).toBeTruthy()
  expect(within(server).getByText(help)).toBeTruthy()
  expect(within(server).getByText('Not set')).toBeTruthy()
  fireEvent.click(within(server).getByRole('button', { name: 'Add token' }))
  const field = within(server).getByPlaceholderText('Paste your token') as HTMLInputElement
  expect(field.type).toBe('password')
  fireEvent.change(field, { target: { value: ' scrape-token ' } })
  fireEvent.click(within(server).getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(patched).toEqual({ KOWNIP_METRICS_TOKEN: 'scrape-token' }))
})

test('an unchanged proxy list is not sent', async () => {
  items.push(proxies())
  const fetches = vi.fn()
  mount((_url, init) => { if (init?.method === 'PATCH') fetches(); return json({ items }) }, '/networking')
  const field = await screen.findByRole('textbox', { name: 'Trusted Proxies' })
  fireEvent.change(field, { target: { value: '127.0.0.0/8, ::1' } })
  fireEvent.blur(field)
  expect((field as HTMLTextAreaElement).value).toBe('127.0.0.0/8\n::1')
  expect(fetches).not.toHaveBeenCalled()
})

const hwItems = (): Record<string, unknown>[] => [
  setting({ key: 'KOWNIP_TRANSCODE_HWACCEL', type: 'enum', value: 'vaapi', default: 'none', options: ['none', 'smart', 'videotoolbox', 'qsv', 'vaapi'], advanced: false }),
  setting({ key: 'KOWNIP_TRANSCODE_HWACCEL_DEVICE', type: 'string', value: '', advanced: true }),
  setting({ key: 'KOWNIP_TRANSCODE_FFMPEG_PATH', type: 'string', value: '/usr/bin/ffmpeg', advanced: false }),
  // a real server always has playback settings; without a row the Playback area drops and no tab bar is drawn
  setting({ key: 'KOWNIP_PLAYBACK_LINK_TTL', type: 'duration', value: '6h', advanced: false }),
]
const hwMount = (hardware: unknown, rows = hwItems()) =>
  mount((url) => (url.includes('/transcode/hardware') ? json({ testing: [], ...(hardware as object) }) : json({ items: rows })), '/playback/settings/playback')

const probe = {
  enabled: true,
  active: 'vaapi',
  testing: [] as string[],
  backends: [
    { name: 'qsv', usable: false, reason: 'driver_error', experimental: false, codecs: [], speed: 0, first_segment: 0 },
    { name: 'vaapi', usable: true, experimental: false, codecs: ['h264'], speed: 13.8, first_segment: 0.9 },
    { name: 'nvenc', usable: true, experimental: true, codecs: ['h264'], speed: 40, first_segment: 0.5 },
    { name: 'software', usable: true, experimental: false, codecs: ['h264'], speed: 4.6, first_segment: 1 },
  ],
}

test('the report says why each GPU cannot be used', async () => {
  hwMount({ enabled: true, active: '', backends: [
    { name: 'gpu', device: '/dev/dri/renderD129', usable: false, reason: 'no_backend', detail: 'no backend is for GPU vendor 0x1af4', experimental: false, codecs: [], speed: 0, first_segment: 0 },
    { name: 'vaapi', device: '/dev/dri/renderD128', usable: false, reason: 'permission_denied', experimental: false, codecs: [], speed: 0, first_segment: 0 },
    probe.backends[3],
  ] })
  fireEvent.click(await screen.findByRole('tab', { name: 'Transcoding' }))
  const report = await screen.findByRole('list', { name: 'Encoders tried' })
  const rows = within(report).getAllByRole('listitem').map((r) => r.textContent)
  expect(rows[0]).toBe('GPU/dev/dri/renderD129kownip has no encoder for this GPUno backend is for GPU vendor 0x1af4')
  expect(rows[1]).toBe('vaapi/dev/dri/renderD128no permission to use the device')
})

test('a server that still waits for ffmpeg says so, and the page shows the report when it comes', async () => {
  let hardware: unknown = { enabled: false, waiting: true, active: '', backends: [], testing: [] }
  mount((url) => (url.includes('/transcode/hardware') ? json(hardware) : json({ items: hwItems() })), '/playback/settings/playback')
  fireEvent.click(await screen.findByRole('tab', { name: 'Transcoding' }))
  expect(await screen.findByText(/still waiting for ffmpeg/)).toBeTruthy()
  expect(screen.queryByText(/Transcoding is off/)).toBeNull()
  hardware = { ...probe, waiting: false }
  expect(await screen.findByRole('list', { name: 'Encoders tried' }, { timeout: 10_000 })).toBeTruthy()
}, 15_000)

test('an encoder that is not tested yet is not called unusable', async () => {
  let hardware: unknown = { ...probe, active: '', backends: [probe.backends[3]], testing: ['qsv', 'vaapi'] }
  mount((url) => (url.includes('/transcode/hardware') ? json(hardware) : json({ items: hwItems() })), '/playback/settings/playback')
  fireEvent.click(await screen.findByRole('tab', { name: 'Transcoding' }))
  expect(await screen.findByText(/^Still testing qsv, vaapi\./)).toBeTruthy()
  expect(screen.queryByText(/No hardware encoder is usable/)).toBeNull()
  // The setting is vaapi: no advice against it before there is an answer.
  fireEvent.mouseEnter(screen.getByRole('heading', { name: 'Hardware Acceleration' }))
  expect(screen.queryByText('Not usable here')).toBeNull()
  hardware = probe
  expect(await screen.findByText(/New streams encode with vaapi/, {}, { timeout: 10_000 })).toBeTruthy()
  expect(screen.queryByText(/^Still testing/)).toBeNull()
}, 15_000)

test('two GPUs with one backend are listed apart, and the first is in use', async () => {
  const gpu = (device: string) => ({ ...probe.backends[1], device })
  hwMount({ enabled: true, active: 'vaapi', backends: [gpu('/dev/dri/renderD128'), gpu('/dev/dri/renderD129'), probe.backends[3]] })
  fireEvent.click(await screen.findByRole('tab', { name: 'Transcoding' }))
  const rows = within(await screen.findByRole('list', { name: 'Encoders tried' })).getAllByRole('listitem')
  expect(rows.map((r) => !!within(r).queryByText('In use'))).toEqual([true, false, false])
  expect(screen.getByText(/One hardware encoder is usable on this machine: vaapi/)).toBeTruthy()
})

test('switching it off saves none', async () => {
  const patched: unknown[] = []
  mount((url, init) => {
    if (init?.method === 'PATCH') patched.push(JSON.parse(String(init.body)))
    return url.includes('/transcode/hardware') ? json(probe) : json({ items: hwItems() })
  }, '/playback/settings/playback')
  fireEvent.click(await screen.findByRole('tab', { name: 'Transcoding' }))
  fireEvent.click(await screen.findByRole('switch', { name: 'On' }))
  await waitFor(() => expect(patched).toEqual([{ KOWNIP_TRANSCODE_HWACCEL: 'none' }]))
})


test('the notice points at a faster encoder when a slower one is chosen', async () => {
  const rows = hwItems()
  rows[0] = { ...rows[0], value: 'qsv' }
  hwMount({ enabled: true, active: 'qsv', backends: [
    { name: 'qsv', usable: true, experimental: false, codecs: ['h264'], speed: 5, first_segment: 0.9 },
    probe.backends[1],
    probe.backends[3],
  ] }, rows)
  fireEvent.click(await screen.findByRole('tab', { name: 'Transcoding' }))
  await screen.findByText(/New streams encode with/)
  fireEvent.mouseEnter(screen.getByRole('heading', { name: 'Hardware Acceleration' }))
  expect(await screen.findByText('A faster encoder is available')).toBeTruthy()
})

const providerItems = (provider = 'tmdb', tmdb: Record<string, unknown> = {}) => [
  setting({ key: 'KOWNIP_METADATA_PROVIDER', type: 'enum', value: provider, default: 'tmdb', options: ['tmdb', 'tvdb', 'hybrid'], description: 'Which server supplies metadata.' }),
  setting({ key: 'KOWNIP_METADATA_TMDB_API_KEY', type: 'secret', set: true, source: 'default', description: 'Your TMDB key.', ...tmdb }),
  setting({ key: 'KOWNIP_METADATA_TVDB_API_KEY', type: 'secret', set: false, description: 'Your TVDB key.' }),
  setting({ key: 'KOWNIP_METADATA_LANGUAGE', type: 'string', value: 'en-US', advanced: false }),
]

test('the TMDB key is the one that comes with moss, or your own', async () => {
  let patched: unknown
  mount((_url, init) => {
    if (init?.method === 'PATCH') patched = JSON.parse(String(init.body))
    return json({ items: providerItems('tmdb') })
  }, '/library/settings/metadata')
  await screen.findByRole('tab', { name: 'Metadata', selected: true })
  expect(screen.getByText('Default')).toBeTruthy()
  expect((screen.getByRole('radio', { name: 'Use provided' }) as HTMLInputElement).checked).toBe(true)
  expect(screen.queryByPlaceholderText('Paste your key')).toBeNull()
  fireEvent.click(screen.getByRole('radio', { name: 'Bring your own' }))
  const field = screen.getByPlaceholderText('Paste your key') as HTMLInputElement
  expect(field.type).toBe('password')
  fireEvent.change(field, { target: { value: ' my-tmdb-key ' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(patched).toEqual({ KOWNIP_METADATA_TMDB_API_KEY: 'my-tmdb-key' }))
})

test('a link to a playback setting moves to the Playback page', async () => {
  Element.prototype.scrollIntoView = vi.fn()
  mount(() => json({ items }), '/settings?setting=admin.settings.playback.link_ttl')
  expect(await screen.findByRole('dialog', { name: /^Setting: / })).toBeTruthy()
  expect(document.querySelector('[data-setting="KOWNIP_PLAYBACK_LINK_TTL"]')).toBeTruthy()
})

test('a link from search opens a Library settings tab and points at the named row', async () => {
  Element.prototype.scrollIntoView = vi.fn()
  mount(() => json({ items }), '/settings?area=metadata&setting=admin.settings.metadata.language')
  expect(await screen.findByRole('dialog', { name: 'Setting: Metadata Language' })).toBeTruthy()
  expect(screen.getByRole('heading', { name: 'Library' })).toBeTruthy()
  expect(screen.getByRole('tab', { name: 'Metadata', selected: true })).toBeTruthy()
  expect(screen.getByRole('switch', { name: 'Advanced' })).toHaveAttribute('aria-checked', 'true')
  expect(document.querySelector('[data-setting="KOWNIP_METADATA_LANGUAGE"][data-spot-target]')).toBeTruthy()
})

test('a cache size is typed with a unit and saved to kownip in bytes', async () => {
  localStorage.setItem('kow.settings.advanced', '1')
  const row = setting({ key: 'KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES', value: 2147483648, default: 1073741824, minimum: 1, source: 'stored' })
  const bodies: unknown[] = []
  mount((_url, init) => {
    if (init?.method === 'PATCH') bodies.push(JSON.parse(String(init.body)))
    return json({ items: [row] })
  }, '/playback/settings/playback')
  const field = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Media Cache Size' })
  expect(field.value).toBe('2G')
  expect(screen.getByText('Default 1G')).toBeTruthy()

  fireEvent.change(field, { target: { value: '512' } })
  fireEvent.blur(field)
  expect(await screen.findByText('Use a size such as 512M or 2G.')).toBeTruthy()
  expect(bodies).toEqual([])

  fireEvent.change(field, { target: { value: '512M' } })
  fireEvent.blur(field)
  await waitFor(() => expect(bodies).toHaveLength(1))
  expect(JSON.stringify(bodies[0])).toContain('"KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES":536870912')
})

test('Settings has the Diagnostics and API tabs, which show without settings of their own', async () => {
  mount((url) => (url.includes('/logs/status') ? json({ debug_until: null }) : json({ items })), '/settings')
  fireEvent.click(await screen.findByRole('tab', { name: 'API' }))
  expect(await screen.findByRole('link', { name: 'YAML' })).toBeTruthy()
  fireEvent.click(screen.getByRole('tab', { name: 'Diagnostics' }))
  expect(await screen.findByRole('radiogroup', { name: 'Log level' })).toBeTruthy()
})

test.each([['/developer', 'API'], ['/developer?area=diagnostics', 'Diagnostics']])('an old link to %s opens the %s tab of Settings', async (path, tab) => {
  mount((url) => (url.includes('/logs/status') ? json({ debug_until: null }) : json({ items })), path)
  expect(await screen.findByRole('tab', { name: tab, selected: true })).toBeTruthy()
})

test('the count of the settings that can change here is of the tab on screen', async () => {
  localStorage.setItem('kow.settings.advanced', '1')
  mount(() => json({ items }), '/settings')
  // The General tab has these two, both set outside the portal. The page has more settings on its other tabs.
  expect(await screen.findByText(/^0 of 2 settings can be changed here\./)).toBeInTheDocument()
})

const CONVERSIONS = 'KOWNIP_TRANSCODE_MAX_CONVERSIONS'

/** Mounts the Playback tab with the limit at `value`; returns what was sent. moss answers with the new value. */
async function mountLimit(value: number) {
  const sent: Record<string, unknown>[] = []
  const show = (n: number) => { items = items.map((i) => (i.key === CONVERSIONS ? { ...i, value: n, source: n === 0 ? 'default' : 'file' } : i)) }
  show(value)
  mount((_url, init) => {
    if (init?.method === 'PATCH') {
      const body = JSON.parse(String(init.body)) as Record<string, number>
      sent.push(body)
      show(body[CONVERSIONS]!)
    }
    return json({ items })
  }, '/playback/settings/playback')
  const row = (await screen.findByText('Video Conversions at Once')).closest('.kow-set-row') as HTMLElement
  return { row: within(row), sent }
}

test('the limit on video conversions shows what Automatic comes to, and takes no limit or a number', async () => {
  const { row, sent } = await mountLimit(0)
  expect((row.getByRole('radio', { name: 'Automatic (2)' }) as HTMLInputElement).checked).toBe(true)
  expect(row.queryByRole('textbox')).toBeNull()

  fireEvent.click(row.getByRole('radio', { name: 'No limit' }))
  await waitFor(() => expect((row.getByRole('radio', { name: 'No limit' }) as HTMLInputElement).checked).toBe(true))

  fireEvent.click(row.getByRole('radio', { name: 'Number' }))
  const field = await row.findByRole('textbox') as HTMLInputElement
  await waitFor(() => expect(field.value).toBe('2'))
  fireEvent.change(field, { target: { value: '3' } })
  fireEvent.blur(field)
  await waitFor(() => expect(sent).toEqual([{ [CONVERSIONS]: -1 }, { [CONVERSIONS]: 2 }, { [CONVERSIONS]: 3 }]))
  expect(row.getByText('Default Automatic')).toBeTruthy()
})

test('a limit that is not a number of videos is not sent', async () => {
  const { row, sent } = await mountLimit(2)
  const field = row.getByRole('textbox')
  for (const wrong of ['0', '-1', 'many', '']) {
    fireEvent.change(field, { target: { value: wrong } })
    fireEvent.blur(field)
    expect(await row.findByText('Enter a whole number of 1 or more.')).toBeTruthy()
  }
  expect(sent).toEqual([])
})
