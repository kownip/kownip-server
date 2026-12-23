import { MemoryRouter } from 'react-router'
import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { PresetsDialog } from './RulePresets'
import { guidePreset } from '../pages/testPreset'
import type { RulePreset } from '../api/queries/rulePresets'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const item = (id: string, kind: RulePreset['kind'], group: string, name: string): RulePreset => ({ id, kind, group, name, qualities: ['Bluray-1080p', 'WEB 1080p'] })
const LIST = {
  source: guidePreset().source,
  items: [item('m1', 'movies', 'Standard', 'HD Bluray + WEB'), item('m2', 'movies', 'Standard', 'UHD Bluray + WEB'), item('m3', 'movies', 'Anime', '[Anime] Remux-1080p'), item('s1', 'series', 'Standard', 'WEB-1080p')],
}
const LIMITS = { min: 5, preferred: null, max: null }
const QUALITIES = [{ key: 'bluray-1080p', name: 'Bluray-1080p', title: 'Bluray-1080p', limits: LIMITS, defaults: LIMITS, customized: false }]

function open(refuse?: { status: number; error: unknown }, defaultProfile: string | null = 'p1') {
  const sent: { method: string; path: string; body?: { formats: { format: { name: string } }[]; profiles: Record<string, unknown>[] } }[] = []
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]!
    sent.push({ method: init?.method ?? 'GET', path, body: init?.body ? JSON.parse(String(init.body)) : undefined })
    const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status })
    if (path === '/api/v1/admin/rule-presets') return json(LIST)
    if (path.startsWith('/api/v1/admin/rule-presets/')) return json(guidePreset())
    if (path === '/api/v1/admin/acquisition-defaults') return json({ profile_id: defaultProfile })
    if (path === '/api/v1/admin/qualities') return json({ items: QUALITIES })
    if (path === '/api/v1/admin/rule-file-imports') return refuse ? json({ error: refuse.error }, refuse.status) : json({ formats: 3, profiles: 1, qualities: 0 })
    return json({ error: { code: 'not_found', message: path } }, 404)
  }))
  const onSaved = vi.fn()
  render(<MemoryRouter><QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><PresetsDialog onClose={() => {}} onSaved={onSaved} /></QueryClientProvider></MemoryRouter>)
  return { onSaved, stored: () => sent.filter((s) => s.method === 'POST') }
}
const button = (name: string | RegExp) => screen.getByRole('button', { name })
const review = async () => {
  fireEvent.click(await screen.findByRole('radio', { name: /^HD Bluray \+ WEB/ }))
  fireEvent.click(button('Continue'))
  await screen.findByRole('textbox', { name: 'Name of the profile' })
}

test('the picker shows the presets of one kind and group, and always has one picked that shows', async () => {
  open()
  expect(await screen.findByRole('radio', { name: /^HD Bluray \+ WEB/ })).toBeChecked()
  expect(screen.getByText('TRaSH Guides, 18 December 2026 (f814e72)')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('tab', { name: 'Anime' }))
  expect(screen.getByRole('radio', { name: /Remux-1080p/ })).toBeChecked()
  fireEvent.click(screen.getByRole('radio', { name: 'Series' }))
  expect(screen.getByRole('radio', { name: /^WEB-1080p/ })).toBeChecked()
  expect(screen.queryByRole('tab', { name: 'Anime' })).not.toBeInTheDocument()
})

test('a preset is shown in full, nothing is stored before Save, and one request stores it', async () => {
  const { onSaved, stored } = open()
  await review()
  expect(screen.getByRole('dialog', { name: 'Add “HD Bluray + WEB”' })).toBeInTheDocument()
  expect(screen.getByText(/This adds 1 quality profile and 3 custom formats\. 1 is already here\./)).toBeInTheDocument()
  const formats = within(screen.getByRole('region', { name: 'Custom formats' }))
  expect(formats.getByText(/Already here, changed\. Yours is used/)).toBeInTheDocument()
  expect(formats.getByText('1,800')).toBeInTheDocument()
  expect(formats.getByText('2 formats of the guide have no score in this profile and are left out.')).toBeInTheDocument()
  expect(within(await screen.findByRole('region', { name: 'Sizes' })).getByText('50.8')).toBeInTheDocument()
  expect(stored()).toHaveLength(0)
  fireEvent.click(button('Add profile and 3 formats'))
  await waitFor(() => expect(onSaved).toHaveBeenCalledWith('Added 1 quality profile and 3 custom formats. Choose the profile in a library to use it.'))
  expect(stored()).toHaveLength(1)
  expect(stored()[0]!.body!.formats.map((f) => f.format.name)).toEqual(['HD Bluray Tier 01', 'LQ (movies)', 'x265 (HD) (2)'])
})

test('the first profile of a server becomes its default, and the dialog says so', async () => {
  const { onSaved } = open(undefined, null)
  await review()
  expect(await screen.findByText(/As your first profile it becomes the server default\./)).toBeInTheDocument()
  fireEvent.click(button('Add profile and 3 formats'))
  await waitFor(() => expect(onSaved).toHaveBeenCalledWith('Added 1 quality profile and 3 custom formats. The profile is the server default.'))
})

test('groups, single formats, the one here, the name and the sizes can be chosen', async () => {
  const { onSaved, stored } = open()
  await review()
  fireEvent.click(screen.getByRole('checkbox', { name: 'Unwanted Formats' }))
  fireEvent.click(button('Show the formats of Movie Versions'))
  fireEvent.click(screen.getByRole('checkbox', { name: 'IMAX' }))
  expect(button('Hide the formats of Movie Versions')).toHaveTextContent('1 of 2')
  fireEvent.click(button(/What to do with x265 \(HD\)/))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Use the one here' }))
  fireEvent.click(await screen.findByRole('checkbox', { name: "Use the guide's sizes in this profile" }))
  const name = screen.getByRole('textbox', { name: 'Name of the profile' })
  fireEvent.change(name, { target: { value: ' ' } })
  expect(button('Add profile and 2 formats')).toBeDisabled()
  fireEvent.change(name, { target: { value: 'Films HD' } })
  fireEvent.click(button('Add profile and 2 formats'))
  await waitFor(() => expect(onSaved).toHaveBeenCalled())
  const body = stored()[0]!.body!
  expect(body.formats.map((f) => f.format.name)).toEqual(['HD Bluray Tier 01', 'IMAX'])
  expect(body.profiles[0]).toMatchObject({ name: 'Films HD', sizes: [], scores: [{ format: 'tier' }, { format: 'f-x265' }, { format: 'imax' }] })
})

test('a refusal stays in the dialog, and the way back leaves the choices behind', async () => {
  const { onSaved } = open({ status: 409, error: { code: 'profile_name_taken', message: 'x', details: { name: 'HD Bluray + WEB' } } })
  await review()
  fireEvent.click(button('Add profile and 3 formats'))
  expect(await screen.findByRole('alert')).toHaveTextContent('Another profile has the name HD Bluray + WEB. Choose another name.')
  expect(onSaved).not.toHaveBeenCalled()
  fireEvent.click(button('Back to the presets'))
  expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  expect(await screen.findByRole('radio', { name: /^HD Bluray \+ WEB/ })).toBeChecked()
})
