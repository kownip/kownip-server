import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const refuse = (status: number, code: string, message = code) => json({ error: { code, message } }, status)

const inHours = (hours: number) => new Date(Date.now() + hours * 3_600_000).toISOString()
type Row = {
  id: string; label: string; scope: string; schedule: string; cadence_s: number | null
  last_run: string | null; next_run: string | null; runs_as_task: boolean; setting?: string; library_id?: string
}
const server = (id: string, label: string, schedule: string, cadence_s: number | null, over: Partial<Row> = {}): Row => ({
  id, label, scope: 'server', schedule, cadence_s, last_run: null, next_run: inHours(1), runs_as_task: true, ...over,
})

/** The RSS sync's schedule is a number of minutes. */
const RSS_SETTING = {
  key: 'KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES', type: 'integer', value: 15, default: 15, minimum: 0, source: 'default',
  advanced: false, writable: true, restart_required: false, description: 'How often kownip reads the newest releases.',
}

let schedules: Row[]
let calls: { key: string; body: unknown }[]
let patchSettings: (body: Record<string, unknown>) => Response
let patchLibrary: (body: Record<string, unknown>) => Response

beforeEach(() => {
  localStorage.clear()
  calls = []
  schedules = [
    server('metadata.sweep', 'Stored Title Data Sweep', '24h0m0s', 86400, { setting: 'KOWNIP_METADATA_SWEEP_SCHEDULE' }),
    server('db.backup', 'Database Snapshot', '24h0m0s', 86400, { setting: 'KOWNIP_JOBS_SNAPSHOT_SCHEDULE' }),
    server('downloads.refresh', 'Download Queue Refresh', '1m0s', 60),
    server('scan.a', 'Scan Films', '6h0m0s', 21600, { scope: 'library', library_id: 'a' }),
  ]
  patchSettings = (body) => {
    // moss applies it at once: the list shows the new schedule and its next run.
    const [key, value] = Object.entries(body)[0] as [string, string | number]
    // A schedule is always text: a setting in minutes comes back as a duration.
    const schedule = typeof value === 'number' ? `${value}m0s` : value
    schedules = schedules.map((s) => (s.setting === key ? { ...s, schedule, cadence_s: null, next_run: inHours(5) } : s))
    return json({ items: [] })
  }
  patchLibrary = (body) => {
    schedules = schedules.map((s) => (s.id === 'scan.a' ? { ...s, schedule: String(body.scan_schedule), cadence_s: 43200, next_run: inHours(12) } : s))
    return json({ id: 'a', name: 'Films' })
  }
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    calls.push({ key: `${method} ${path}`, body })
    if (path === '/api/v1/admin/schedules' && method === 'GET') return json({ items: schedules })
    if (path === '/api/v1/admin/schedules/check') return json({ schedule: body.schedule, kind: 'interval', time_zone: 'UTC', next_runs: [] })
    if (path === '/api/v1/admin/config' && method === 'PATCH') return patchSettings(body)
    if (path === '/api/v1/admin/config') return json({ items: [RSS_SETTING] })
    if (path === '/api/v1/libraries/a' && method === 'PATCH') return patchLibrary(body)
    return refuse(404, 'not_found')
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function renderScheduled() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[adminPath('/jobs/scheduled')]}>
        <PagesMount />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

const sent = (key: string) => calls.filter((c) => c.key === key)
const rowOf = (label: string) => screen.getByText(label, { selector: '.sj-name' }).closest('li')!
const changeButton = (label: string) => within(rowOf(label)).getByRole('button', { name: new RegExp(`^.+\\. Change the schedule of ${label}$`) })

test('a day is read as "Every day", not as "24h"', async () => {
  renderScheduled()
  await screen.findByText('Stored Title Data Sweep')
  expect(within(rowOf('Stored Title Data Sweep')).getByText('Every Day')).toBeInTheDocument()
  expect(within(rowOf('Download Queue Refresh')).getByText('Every Minute')).toBeInTheDocument()
  expect(screen.queryByText('24h')).toBeNull()
})

test('a job whose schedule is a setting shows its interval as a button; a fixed one is plain text', async () => {
  renderScheduled()
  await screen.findByText('Stored Title Data Sweep')
  expect(changeButton('Stored Title Data Sweep')).toHaveTextContent('Every Day')
  expect(changeButton('Database Snapshot')).toHaveTextContent('Every Day')
  expect(changeButton('Scan Films')).toHaveTextContent('Every 6 Hours')
  const fixed = rowOf('Download Queue Refresh')
  expect(within(fixed).queryByRole('button', { name: /Change the schedule/ })).toBeNull()
  expect(within(fixed).getByText('Every Minute').tagName).toBe('SPAN')
})

test('changing a schedule saves the same setting as the settings page, and the row shows the new interval and next run', async () => {
  renderScheduled()
  await screen.findByText('Stored Title Data Sweep')
  fireEvent.click(changeButton('Stored Title Data Sweep'))
  const dialog = await screen.findByRole('dialog', { name: 'Change Schedule' })
  expect(within(dialog).getByText(/“Stored Title Data Sweep Schedule”/)).toBeInTheDocument()
  expect((within(dialog).getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(true)
  fireEvent.click(within(dialog).getByRole('button', { name: /^Schedule of Stored Title Data Sweep:/ }))
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Every Day at 3:00 AM' }))
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent('PATCH /api/v1/admin/config')).toHaveLength(1))
  expect(sent('PATCH /api/v1/admin/config')[0]!.body).toEqual({ KOWNIP_METADATA_SWEEP_SCHEDULE: '0 3 * * *' })
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Change Schedule' })).toBeNull())
  // The list is read again, so the row shows what moss now says.
  expect(await within(rowOf('Stored Title Data Sweep')).findByText('Every Day at 3:00 AM')).toBeInTheDocument()
  expect(within(rowOf('Stored Title Data Sweep')).getByText(/^(Today|Yesterday|Tomorrow|\w{3} \d+,) .*\d:\d\d/)).toBeInTheDocument()
})

test('the database snapshot cannot be set to manual here', async () => {
  renderScheduled()
  await screen.findByText('Database Snapshot')
  fireEvent.click(changeButton('Database Snapshot'))
  const dialog = await screen.findByRole('dialog', { name: 'Change Schedule' })
  fireEvent.click(within(dialog).getByRole('button', { name: /^Schedule of Database Snapshot:/ }))
  expect(screen.getByRole('menuitemradio', { name: 'Every Hour' })).toBeInTheDocument()
  expect(screen.queryByRole('menuitemradio', { name: 'Manual Only' })).toBeNull()
})

test("a library scan changes the library's own schedule, and may be set to manual", async () => {
  renderScheduled()
  await screen.findByText('Scan Films')
  fireEvent.click(changeButton('Scan Films'))
  const dialog = await screen.findByRole('dialog', { name: 'Change Schedule' })
  expect(within(dialog).getByText(/This library keeps its own schedule/)).toBeInTheDocument()
  fireEvent.click(within(dialog).getByRole('button', { name: /^Schedule of Scan Films:/ }))
  expect(screen.getByRole('menuitemradio', { name: 'Manual Only' })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Every 12 Hours' }))
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent('PATCH /api/v1/libraries/a')).toHaveLength(1))
  expect(sent('PATCH /api/v1/libraries/a')[0]!.body).toEqual({ scan_schedule: '12h' })
  expect(sent('PATCH /api/v1/admin/config')).toHaveLength(0)
  expect(await within(rowOf('Scan Films')).findByText('Every 12 Hours')).toBeInTheDocument()
})

test('the RSS sync asks for minutes: it saves a number, and a refusal stays in the dialog', async () => {
  schedules.push(server('wanted.rss', 'RSS Sync', '15m0s', 900, { setting: RSS_SETTING.key }))
  const accept = patchSettings
  patchSettings = () => json({ error: { code: 'invalid_value', message: 'x', details: { key: RSS_SETTING.key, reason: 'must be 0 (off) or at least 10' } } }, 400)
  renderScheduled()
  await screen.findByText('RSS Sync')
  fireEvent.click(changeButton('RSS Sync'))
  const dialog = await screen.findByRole('dialog', { name: 'Change Schedule' })
  const field = within(dialog).getByLabelText('RSS Sync Interval (minutes)')
  expect(field).toHaveValue('15')
  fireEvent.change(field, { target: { value: '5' } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
  expect(await within(dialog).findByRole('alert')).toHaveTextContent('This must be 0 (off) or at least 10.')

  patchSettings = accept
  fireEvent.change(field, { target: { value: '30' } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Change Schedule' })).toBeNull())
  expect(sent('PATCH /api/v1/admin/config').map((c) => c.body)).toEqual([{ [RSS_SETTING.key]: 5 }, { [RSS_SETTING.key]: 30 }])
})

test('a refusal shows on the row, and the dialog closes', async () => {
  patchSettings = () => refuse(400, 'invalid_setting', 'no')
  renderScheduled()
  await screen.findByText('Stored Title Data Sweep')
  fireEvent.click(changeButton('Stored Title Data Sweep'))
  const dialog = await screen.findByRole('dialog', { name: 'Change Schedule' })
  fireEvent.click(within(dialog).getByRole('button', { name: /^Schedule of Stored Title Data Sweep:/ }))
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Every 6 Hours' }))
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
  expect(await within(rowOf('Stored Title Data Sweep')).findByRole('alert')).toHaveTextContent('kownip does not allow changing this setting.')
  expect(screen.queryByRole('dialog', { name: 'Change Schedule' })).toBeNull()
  // Nothing changed on the row.
  expect(within(rowOf('Stored Title Data Sweep')).getByText('Every Day')).toBeInTheDocument()
})
