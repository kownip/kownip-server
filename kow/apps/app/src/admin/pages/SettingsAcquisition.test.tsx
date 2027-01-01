import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { ToastProvider } from '@kow/shared'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'
import { emptyAnswer } from '../testEmptyAnswer'

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { 'Content-Type': 'application/json' } })
const setting = (key: string, value: string, over: Record<string, unknown> = {}) => ({
  key, value, type: 'enum', options: ['true', 'false'], default: 'false', source: 'default', advanced: false, writable: true, restart_required: false, description: 'A setting.', ...over,
})

let running: boolean
let saved: string
let patched: unknown[]

beforeEach(() => {
  localStorage.clear()
  running = false
  saved = 'false'
  patched = []
  // As moss does: the new value is saved, and the running server keeps the old one until a restart.
  const config = () => json({ items: [
    setting('KOWNIP_SERVER_NAME', 'kownip', { type: 'string', options: undefined }),
    setting('KOWNIP_ACQUISITION_ENABLED', saved, { restart_required: saved !== String(running) }),
    setting('KOWNIP_ACQUISITION_REQUIRE_APPROVAL', 'true'),
    setting('KOWNIP_ACQUISITION_RETENTION_DAYS', '0', { type: 'integer', options: undefined }),
    setting('KOWNIP_SEARCH_ONLINE_FOR_USERS', 'true'),
    setting('KOWNIP_METADATA_EPISODES_WITHOUT_FILES', 'true'),
    setting('KOWNIP_SEARCH_ALIAS_LANGUAGES', 'en', { type: 'string', options: undefined }),
  ] })
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0]!
    if (path === '/api/v1/server') return json({ name: '', acquisition: running })
    if (path === '/api/v1/admin/config') {
      if (init?.method === 'PATCH') {
        const patch = JSON.parse(String(init.body)) as Record<string, string>
        patched.push(patch)
        saved = patch.KOWNIP_ACQUISITION_ENABLED ?? saved
      }
      return config()
    }
    return json(emptyAnswer(path))
  }))
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

function mount(path = '/settings') {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <ToastProvider>
        <MemoryRouter initialEntries={[adminPath(path)]}><PagesMount /></MemoryRouter>
      </ToastProvider>
    </QueryClientProvider>,
  )
}
const section = async () => within((await screen.findByRole('heading', { name: 'Acquisition' })).closest('section')!)

test('General has the Acquisition switch, off; turning it on saves the setting and says a restart is needed', async () => {
  mount()
  const acquisition = await section()
  expect(acquisition.getByText(/only serves the libraries you have/)).toBeInTheDocument()
  expect(acquisition.getByText('Find and Download Media')).toBeInTheDocument()
  expect(acquisition.queryByText('Restart Needed')).toBeNull()
  const toggle = acquisition.getByRole('switch', { name: 'Off' })
  expect(toggle).not.toBeChecked()
  fireEvent.click(toggle)
  await waitFor(() => expect(patched).toEqual([{ KOWNIP_ACQUISITION_ENABLED: 'true' }]))
  expect(await acquisition.findByRole('switch', { name: 'On' })).toBeChecked()
  expect(await acquisition.findByText('Restart Needed')).toBeInTheDocument()
})

test('the switch stays on a server that has acquisition, to turn it off', async () => {
  running = true
  saved = 'true'
  mount()
  fireEvent.click((await section()).getByRole('switch', { name: 'On' }))
  await waitFor(() => expect(patched).toEqual([{ KOWNIP_ACQUISITION_ENABLED: 'false' }]))
})

test.each(['acquisition.require_approval', 'search.online_for_users'])('a link to %s opens the Acquisition switch while acquisition is off', async (name) => {
  mount(`/settings?setting=admin.settings.${name}`)
  await section()
  await waitFor(() => expect(document.querySelector('[data-setting="KOWNIP_ACQUISITION_ENABLED"][data-spot-target]')).toBeTruthy())
})

test('a link to a request setting opens the request settings while acquisition is on', async () => {
  running = true
  saved = 'true'
  mount('/settings?setting=admin.settings.acquisition.require_approval')
  await waitFor(() => expect(document.querySelector('[data-setting="KOWNIP_ACQUISITION_REQUIRE_APPROVAL"] [role="switch"]')).toBeTruthy())
  expect(screen.getByRole('heading', { name: 'Requests', level: 1 })).toBeInTheDocument()
})

test('a link to a release limit opens the Downloads settings while acquisition is on', async () => {
  running = true
  saved = 'true'
  mount('/settings?setting=admin.settings.acquisition.retention_days')
  await waitFor(() => expect(document.querySelector('[data-setting="KOWNIP_ACQUISITION_RETENTION_DAYS"]')).toBeTruthy())
  expect(screen.getByRole('heading', { name: 'Downloads', level: 1 })).toBeInTheDocument()
})

test.each([true, false])('the settings about titles and episodes that the server does not hold show only with acquisition (%s)', async (on) => {
  running = on
  mount('/library/settings/metadata')
  const search = within((await screen.findByRole('heading', { name: 'Search' })).closest('section')!)
  expect(search.getByText(/which translated titles are searchable/)).toBeInTheDocument()
  if (on) await search.findByText(/Control online searches/)
  const keys = [...document.querySelectorAll('[data-setting]')].map((row) => row.getAttribute('data-setting'))
  expect(keys).toContain('KOWNIP_SEARCH_ALIAS_LANGUAGES')
  expect(keys.includes('KOWNIP_SEARCH_ONLINE_FOR_USERS')).toBe(on)
  expect(keys.includes('KOWNIP_METADATA_EPISODES_WITHOUT_FILES')).toBe(on)
  expect(document.body.textContent!.includes('online searches')).toBe(on)
})
