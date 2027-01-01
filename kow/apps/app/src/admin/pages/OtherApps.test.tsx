import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'

interface Key { id: string; name: string; user_id: string; username: string; created_at: string; last_used_at: string | null; revoked_at: string | null }
interface Setting { key: string; type: string; value?: string | number; minimum?: number; default?: string | number; source: string; writable: boolean; restart_required: boolean; description: string; options?: string[] }

const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const refuse = (status: number, code: string, details?: unknown, message = code) => json(status, { error: { code, message, details } })

const key = (id: string, name: string, extra: Partial<Key> = {}): Key => ({
  id, name, user_id: 'u-linus', username: 'linus', created_at: '2026-11-20T10:00:00Z', last_used_at: null, revoked_at: null, ...extra,
})
const setting = (k: string, value?: string, extra: Partial<Setting> = {}): Setting => ({
  key: k, type: 'string', value, source: value === undefined ? 'default' : 'stored', writable: true, restart_required: false, description: '', ...extra,
})

let calls: { key: string; body: unknown }[]
let keys: Key[]
let settings: Setting[]
let createAnswer: (() => Response) | undefined
let patchAnswer: ((body: Record<string, unknown>) => Response | undefined) | undefined
let rebuildAnswer: () => Response
let strmStatus: unknown
let nfsListener: unknown
let jellyfinListener: unknown
let mountStatus: unknown
let acquisition: boolean

beforeEach(() => {
  localStorage.clear()
  calls = []
  acquisition = true
  createAnswer = undefined
  patchAnswer = undefined
  rebuildAnswer = () => json(202, { id: 'j1', kind: 'export_strm', promoted: false })
  strmStatus = { state: 'ok', message: 'Wrote 12 files.', files_written: 12, files_removed: 3, errors: 0 }
  nfsListener = { listening: false, port: 11111, error: null }
  jellyfinListener = { listening: false, port: 8096, error: null }
  mountStatus = { state: 'off', path: null, since: new Date(Date.now() - 60 * 60_000).toISOString(), error: null, note: null, last_error: null, last_error_at: null }
  keys = [
    key('k-jelly', 'Jellyfin', { last_used_at: new Date(Date.now() - 5 * 60_000).toISOString() }),
    key('k-old', 'Old Plex', { revoked_at: '2026-11-25T10:00:00Z' }),
  ]
  settings = [
    setting('KOWNIP_SERVER_PUBLIC_URL', 'https://media.example.com'),
    setting('KOWNIP_EXPORT_STRM_ENABLED', 'false', { type: 'enum', options: ['true', 'false'] }),
    setting('KOWNIP_EXPORT_STRM_DIR'),
    setting('KOWNIP_EXPORT_STRM_KEY'),
    setting('KOWNIP_EXPORT_STRM_BASE_URL'),
    setting('KOWNIP_EXPORT_STRM_FILES', 'on_demand', { type: 'enum', options: ['on_demand', 'all'] }),
    setting('KOWNIP_EXPORT_WEBDAV_ENABLED', 'false', { type: 'enum', options: ['true', 'false'] }),
    setting('KOWNIP_EXPORT_NFS_ENABLED', 'false', { type: 'enum', options: ['true', 'false'] }),
    setting('KOWNIP_EXPORT_NFS_PORT', undefined, { type: 'integer', minimum: 1, default: 11111 }),
    setting('KOWNIP_EXPORT_MOUNT_KEY'),
    setting('KOWNIP_EXPORT_MOUNT_PATH'),
    setting('KOWNIP_EXPORT_JELLYFIN_ENABLED', 'false', { type: 'enum', options: ['true', 'false'] }),
    setting('KOWNIP_EXPORT_JELLYFIN_PORT', undefined, { type: 'integer', minimum: 1, default: 8096 }),
    setting('KOWNIP_EXPORT_SABNZBD_ENABLED', 'false', { type: 'enum', options: ['true', 'false'] }),
    setting('KOWNIP_EXPORT_SABNZBD_CATEGORIES', undefined, { default: 'tv,movies,music' }),
    setting('KOWNIP_SERVER_HTTP_ADDR', '0.0.0.0:8080', { writable: false }),
  ]
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    calls.push({ key: `${method} ${path}`, body })
    if (path === '/api/v1/auth/me') return json(200, { id: 'u-ada', username: 'ada', display_name: 'Ada', is_admin: true, disabled: false, created_at: '', updated_at: '' })
    if (path === '/api/v1/server') return json(200, { name: '', version: 'dev', spec_version: '1', signin: { methods: ['password'], artwork: 'forest' }, oidc_provider: true, acquisition })
    if (path === '/api/v1/admin/users') {
      return json(200, { items: [
        { id: 'u-linus', username: 'linus', display_name: 'Linus', is_admin: false, disabled: false, created_at: '', updated_at: '' },
        { id: 'u-ada', username: 'ada', display_name: 'Ada', is_admin: true, disabled: false, created_at: '', updated_at: '' },
      ], next_cursor: null })
    }
    if (path === '/api/v1/admin/access-keys' && method === 'GET') return json(200, { items: keys })
    if (path === '/api/v1/admin/access-keys' && method === 'POST') {
      if (createAnswer) return createAnswer()
      const made = key('k-new', body.name, { user_id: body.user_id, username: body.user_id === 'u-ada' ? 'ada' : 'linus' })
      keys = [...keys, made]
      return json(201, { ...made, secret: 'ksk_secret-shown-once' })
    }
    const one = path.match(/^\/api\/v1\/admin\/access-keys\/([^/]+)$/)
    if (one && method === 'DELETE') {
      keys = keys.map((k) => (k.id === one[1] ? { ...k, revoked_at: '2026-12-01T09:00:00Z' } : k))
      return json(204)
    }
    if (path === '/api/v1/admin/config' && method === 'GET') return json(200, { items: settings })
    if (path === '/api/v1/admin/config' && method === 'PATCH') {
      const refused = patchAnswer?.(body)
      if (refused) return refused
      settings = settings.map((s) => (s.key in body ? { ...s, value: body[s.key] ?? undefined, source: body[s.key] === null ? 'default' : 'stored' } : s))
      return json(200, { items: settings })
    }
    // The schedule list holds only timed work. The NFS export, the mount and the Jellyfin listener are services.
    if (path === '/api/v1/admin/schedules') {
      return json(200, { items: [
        { id: 'export.strm', label: '.strm export', scope: 'server', schedule: '1h0m0s', cadence_s: 3600, last_run: new Date(Date.now() - 2 * 60_000).toISOString(), next_run: null, runs_as_task: false, status: strmStatus },
      ] })
    }
    if (path === '/api/v1/admin/services') return json(200, { nfs: nfsListener, mount: mountStatus, jellyfin: jellyfinListener })
    if (path === '/api/v1/admin/exports/strm/rebuild' && method === 'POST') return rebuildAnswer()
    return json(404, {})
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function renderAt(route: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={[adminPath(route)]}>
          <PagesMount />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

const sent = (k: string) => calls.filter((c) => c.key === k)
const table = () => screen.getByRole('table', { name: 'Access Keys' })
const rowOf = (name: string) => within(table()).getByText(name).closest('tr')!
const rowNamed = (name: string) => screen.getByText(name, { selector: '.kow-set-name' }).closest('li')!

async function openCreate() {
  renderAt('/security/keys')
  await screen.findByText('Jellyfin')
  fireEvent.click(screen.getByRole('button', { name: 'New Access Key' }))
  return screen.findByRole('form', { name: 'New Access Key' })
}

test('shows invalid_name on the name field', async () => {
  createAnswer = () => refuse(400, 'invalid_name', undefined, 'name must be 1 to 200 characters')
  const form = await openCreate()
  await waitFor(() => expect(within(form).getByRole('option', { name: 'Linus (linus)' })).toBeTruthy())
  fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'x' } })
  fireEvent.change(within(form).getByLabelText('User'), { target: { value: 'u-linus' } })
  fireEvent.click(screen.getByRole('button', { name: 'Make Key' }))
  expect(await screen.findByText('Use a name of 1 to 200 characters.')).toBeTruthy()
  expect(within(form).getByLabelText('Name').getAttribute('aria-invalid')).toBe('true')
  expect(screen.queryByRole('alertdialog')).toBeNull()
})

test('revokes a key after a confirm; the key stays listed, greyed', async () => {
  renderAt('/security/keys')
  await screen.findByText('Jellyfin')
  fireEvent.click(within(rowOf('Jellyfin')).getByRole('button', { name: 'Actions for Jellyfin' }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Revoke' }))
  const dialog = await screen.findByRole('alertdialog')
  expect(dialog.textContent).toContain('can no longer read the library')
  expect(sent('DELETE /api/v1/admin/access-keys/k-jelly')).toHaveLength(0)
  fireEvent.click(within(dialog).getByRole('button', { name: 'Revoke' }))
  await waitFor(() => expect(sent('DELETE /api/v1/admin/access-keys/k-jelly')).toHaveLength(1))
  await waitFor(() => expect(rowOf('Jellyfin').className).toContain('is-revoked'))
  expect(within(rowOf('Jellyfin')).queryByRole('button', { name: /^Actions for/ })).toBeNull()
})

/* .strm export */

test('without acquisition there is no choice of files: the export holds all of them', async () => {
  acquisition = false
  renderAt('/library/settings/sharing')
  expect(await screen.findByText('Wrote 12 files.')).toBeTruthy()
  expect(screen.queryByRole('radiogroup', { name: 'Files' })).toBeNull()
  expect(screen.queryByRole('radio', { name: 'Only On-demand' })).toBeNull()
  expect(document.body.textContent).not.toMatch(/Usenet|torrent|provider/)
  expect(screen.queryByText('Connect a SABnzbd App')).toBeNull()
})

test('a refused base URL names the setting in words', async () => {
  patchAnswer = () => refuse(400, 'invalid_value', { key: 'KOWNIP_EXPORT_STRM_BASE_URL', reason: 'KOWNIP_EXPORT_STRM_BASE_URL must be an http or https URL' })
  renderAt('/library/settings/sharing')
  const input = within(await screen.findByText('Base URL', { selector: '.kow-set-name' }).then((n) => n.closest('li')!)).getByRole('textbox')
  fireEvent.change(input, { target: { value: 'kownip:8080' } })
  fireEvent.blur(input)
  expect(await within(rowNamed('Base URL')).findByText('The base URL must be an http or https URL.')).toBeTruthy()
  expect(input.getAttribute('aria-invalid')).toBe('true')
})

test('Rebuild now starts a pass (202), and says the export is off on 409', async () => {
  settings = settings.map((s) => (s.key === 'KOWNIP_EXPORT_STRM_ENABLED' ? { ...s, value: 'true' } : s))
  renderAt('/library/settings/sharing')
  await screen.findByText('Wrote 12 files.')
  const button = screen.getByRole('button', { name: 'Rebuild Now' }) as HTMLButtonElement
  expect(button.disabled).toBe(false)
  fireEvent.click(button)
  await waitFor(() => expect(sent('POST /api/v1/admin/exports/strm/rebuild')).toHaveLength(1))
  expect(await screen.findByText('The export is running.')).toBeTruthy()

  rebuildAnswer = () => refuse(409, 'export_off')
  fireEvent.click(screen.getByRole('button', { name: 'Rebuild Now' }))
  expect(await screen.findByText('The export is off. Turn it on first.')).toBeTruthy()
})

test('the switch turns the share on', async () => {
  renderAt('/library/settings/sharing')
  await screen.findByLabelText('WebDAV Address')
  fireEvent.click(within(rowNamed('WebDAV')).getByRole('switch'))
  await waitFor(() => expect(sent('PATCH /api/v1/admin/config')).toHaveLength(1))
  expect(sent('PATCH /api/v1/admin/config')[0]!.body).toEqual({ KOWNIP_EXPORT_WEBDAV_ENABLED: 'true' })
  await waitFor(() => expect(within(rowNamed('WebDAV')).getByRole('switch').getAttribute('aria-checked')).toBe('true'))
})

/* SABnzbd apps */

test('the SABnzbd switch and categories save, and the details come from the public URL', async () => {
  renderAt('/library/settings/sharing')
  expect((await screen.findByLabelText('SABnzbd Host')).textContent).toBe('media.example.com')
  expect(screen.getByLabelText('SABnzbd Port').textContent).toBe('443')
  expect(screen.getByLabelText('SABnzbd URL Base').textContent).toBe('/sabnzbd')
  fireEvent.click(within(rowNamed('SABnzbd Apps')).getByRole('switch'))
  await waitFor(() => expect(sent('PATCH /api/v1/admin/config')).toHaveLength(1))
  expect(sent('PATCH /api/v1/admin/config')[0]!.body).toEqual({ KOWNIP_EXPORT_SABNZBD_ENABLED: 'true' })
  await waitFor(() => expect(within(rowNamed('SABnzbd Apps')).getByRole('switch').getAttribute('aria-checked')).toBe('true'))

  const categories = within(rowNamed('Categories')).getByRole('textbox')
  expect(categories.getAttribute('placeholder')).toBe('tv,movies,music')
  fireEvent.change(categories, { target: { value: 'tv, anime' } })
  fireEvent.blur(categories)
  await waitFor(() => expect(sent('PATCH /api/v1/admin/config')).toHaveLength(2))
  expect(sent('PATCH /api/v1/admin/config')[1]!.body).toEqual({ KOWNIP_EXPORT_SABNZBD_CATEGORIES: 'tv, anime' })
})

test('a SABnzbd app without HTTPS gets the port of the address and a warning', async () => {
  withSetting('KOWNIP_SERVER_PUBLIC_URL', 'http://kownip:8080/')
  renderAt('/library/settings/sharing')
  expect((await screen.findByLabelText('SABnzbd Host')).textContent).toBe('kownip')
  expect(screen.getByLabelText('SABnzbd Port').textContent).toBe('8080')
  const section = screen.getByLabelText('SABnzbd Host').closest('.oa-connect') as HTMLElement
  expect(within(section).getByRole('note').textContent).toContain('does not use HTTPS')
})

/* Local mount */

const MOUNT_PATH = 'KOWNIP_EXPORT_MOUNT_PATH'
const pathField = () => within(rowNamed('Mount the Library at')).getByRole('textbox')
const withSetting = (k: string, value: string) => { settings = settings.map((s) => (s.key === k ? { ...s, value, source: 'stored' } : s)) }

test('the NFS switch and the port save; a port that is not a number is not sent', async () => {
  withSetting('KOWNIP_EXPORT_MOUNT_KEY', 'k-jelly')
  renderAt('/library/settings/sharing')
  await screen.findByText('Off', { selector: '.oa-status-head .pill' })
  fireEvent.click(within(rowNamed('NFS Export')).getByRole('switch'))
  await waitFor(() => expect(sent('PATCH /api/v1/admin/config')).toHaveLength(1))
  expect(sent('PATCH /api/v1/admin/config')[0]!.body).toEqual({ KOWNIP_EXPORT_NFS_ENABLED: 'true' })
  await waitFor(() => expect(within(rowNamed('NFS Export')).getByRole('switch').getAttribute('aria-checked')).toBe('true'))

  const port = within(rowNamed('Port')).getByRole('textbox')
  fireEvent.change(port, { target: { value: 'abc' } })
  fireEvent.blur(port)
  expect(await within(rowNamed('Port')).findByText('Enter a whole number.')).toBeTruthy()
  expect(sent('PATCH /api/v1/admin/config')).toHaveLength(1)
  fireEvent.change(port, { target: { value: '12049' } })
  fireEvent.blur(port)
  await waitFor(() => expect(sent('PATCH /api/v1/admin/config')).toHaveLength(2))
  expect(sent('PATCH /api/v1/admin/config')[1]!.body).toEqual({ KOWNIP_EXPORT_NFS_PORT: 12049 })
})

test('a refused folder shows what is missing under the folder, in plain words', async () => {
  patchAnswer = () => refuse(400, 'invalid_value', {
    key: MOUNT_PATH,
    reason: 'mounting the library needs the NFS export on (KOWNIP_EXPORT_NFS_ENABLED) and a mount key (KOWNIP_EXPORT_MOUNT_KEY)',
  })
  renderAt('/library/settings/sharing')
  await screen.findByText('Off', { selector: '.oa-status-head .pill' })
  fireEvent.change(pathField(), { target: { value: '/Users/ada/kownip' } })
  fireEvent.blur(pathField())
  expect(await within(rowNamed('Mount the Library at')).findByText('Mounting the library needs the NFS export on and a mount key.')).toBeTruthy()
  expect(pathField().getAttribute('aria-invalid')).toBe('true')
})


/* Changes that need a recent sign-in */



/* Where the tabs live */

test.each(['strm', 'webdav', 'mount'])('an old /apps/%s link opens the Sharing tab of the Library settings', async (id) => {
  renderAt(`/apps/${id}`)
  expect(await screen.findByRole('tab', { name: 'Sharing' })).toHaveAttribute('aria-selected', 'true')
  expect(screen.getByRole('heading', { level: 1, name: 'Library' })).toBeTruthy()
})

/* Jellyfin apps */

test('the Jellyfin switch and port save, and the address uses the public URL host and the port', async () => {
  renderAt('/library/settings/sharing')
  expect((await screen.findByLabelText('Jellyfin Address')).textContent).toBe('http://media.example.com:8096')
  fireEvent.click(within(rowNamed('Jellyfin Apps')).getByRole('switch'))
  await waitFor(() => expect(sent('PATCH /api/v1/admin/config')).toHaveLength(1))
  expect(sent('PATCH /api/v1/admin/config')[0]!.body).toEqual({ KOWNIP_EXPORT_JELLYFIN_ENABLED: 'true' })
  await waitFor(() => expect(within(rowNamed('Jellyfin Apps')).getByRole('switch').getAttribute('aria-checked')).toBe('true'))

  jellyfinListener = { listening: true, port: 8097, error: null }
  const port = within(rowNamed('Jellyfin Port')).getByRole('textbox')
  fireEvent.change(port, { target: { value: '8097' } })
  fireEvent.blur(port)
  await waitFor(() => expect(sent('PATCH /api/v1/admin/config')).toHaveLength(2))
  expect(sent('PATCH /api/v1/admin/config')[1]!.body).toEqual({ KOWNIP_EXPORT_JELLYFIN_PORT: 8097 })
  await waitFor(() => expect(screen.getByLabelText('Jellyfin Address').textContent).toBe('http://media.example.com:8097'))
  expect(await within(rowNamed('Jellyfin Apps')).findByText('Listening on port 8097')).toBeTruthy()
  expect(screen.queryByText(/listens only on this computer/)).toBeNull()
})

test('a taken Jellyfin port shows why, and a server on 127.0.0.1 says other devices cannot connect', async () => {
  withSetting('KOWNIP_EXPORT_JELLYFIN_ENABLED', 'true')
  withSetting('KOWNIP_SERVER_HTTP_ADDR', '127.0.0.1:8080')
  jellyfinListener = { listening: false, port: 8096, error: 'cannot listen on 127.0.0.1:8096: address in use' }
  renderAt('/library/settings/sharing')
  await screen.findByLabelText('Jellyfin Address')
  expect(await within(rowNamed('Jellyfin Apps')).findByText('Not listening')).toBeTruthy()
  expect(within(rowNamed('Jellyfin Apps')).getByText('Cannot listen on 127.0.0.1:8096: address in use.')).toBeTruthy()
  expect(screen.getByText(/listens only on this computer/)).toBeTruthy()
})

/* Services */

test('the mount, NFS and Jellyfin states come from the services route, not the schedule list', async () => {
  withSetting('KOWNIP_EXPORT_NFS_ENABLED', 'true')
  nfsListener = { listening: true, port: 11111, error: null }
  mountStatus = { state: 'mounted', path: '/mnt/kownip', since: new Date(Date.now() - 60_000).toISOString(), error: null, note: null, last_error: null, last_error_at: null }
  renderAt('/library/settings/sharing')
  expect(await screen.findByText('Mounted')).toBeTruthy()
  expect(await within(rowNamed('NFS Export')).findByText('Listening on port 11111')).toBeTruthy()
  expect(sent('GET /api/v1/admin/services').length).toBeGreaterThan(0)
})
