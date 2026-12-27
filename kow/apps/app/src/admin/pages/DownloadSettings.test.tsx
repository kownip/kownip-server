import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'
import { emptyAnswer } from '../testEmptyAnswer'
import { acquisitionClient } from '../../testAcquisition'
import { PROTOCOL_CHOICES, protocolChoice } from './acquisition/delayModel'
import { heldStatus, heldTime } from './acquisition/heldModel'

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const setting = (key: string, value: number) => ({
  key, value, type: 'integer', source: 'default', default: value, minimum: 0, advanced: false, writable: true, restart_required: false, description: `About ${key}.`,
})
const PROFILE = {
  id: 'default', enable_usenet: true, enable_torrent: true, preferred_protocol: null, usenet_delay: 0, torrent_delay: 0,
  bypass_if_highest_quality: true, bypass_if_above_score: false, minimum_score: 0, tags: [], order: 0,
}
const INPUT = {
  enable_usenet: true, enable_torrent: true, preferred_protocol: null, usenet_delay: 0, torrent_delay: 0,
  bypass_if_highest_quality: true, bypass_if_above_score: false, minimum_score: 0,
}

let config: ReturnType<typeof setting>[]
let profile: Record<string, unknown>
let sent: { method: string; path: string; body: unknown }[]
let refusal: Response | undefined

beforeEach(() => {
  localStorage.clear()
  config = [
    setting('KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES', 15),
    setting('KOWNIP_ACQUISITION_MINIMUM_AGE_MINUTES', 0),
    setting('KOWNIP_ACQUISITION_RETENTION_DAYS', 0),
    setting('KOWNIP_ACQUISITION_MAXIMUM_SIZE_MB', 0),
    setting('KOWNIP_ACQUISITION_USENET_CACHE_BYTES', 8 * 1024 ** 3),
  ]
  profile = PROFILE
  sent = []
  refusal = undefined
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    if (method !== 'GET') {
      sent.push({ method, path, body })
      if (refusal) return refusal
    }
    if (path === '/api/v1/auth/me') return json(200, { id: 'u-ada', username: 'ada', display_name: 'Ada', is_admin: true, disabled: false, created_at: '', updated_at: '' })
    if (path === '/api/v1/admin/config') {
      if (method === 'PATCH') config = config.map((s) => (s.key in body ? { ...s, value: body[s.key] } : s))
      return json(200, { items: config })
    }
    if (path === '/api/v1/admin/delay-profiles') return json(200, { items: [profile] })
    if (path === '/api/v1/admin/delay-profiles/default') {
      profile = { ...profile, ...body }
      return json(200, profile)
    }
    return json(200, emptyAnswer(String(url)))
  }))
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const open = () => render(
  <QueryClientProvider client={acquisitionClient({ defaultOptions: { queries: { retry: false } } })}>
    <AuthProvider>
      <MemoryRouter initialEntries={[adminPath('/download/settings')]}><PagesMount /></MemoryRouter>
    </AuthProvider>
  </QueryClientProvider>,
)
const row = async (name: string) => within((await screen.findByText(name, { selector: '.kow-set-name' })).closest('li') as HTMLElement)
const type = (field: HTMLElement, text: string) => {
  fireEvent.change(field, { target: { value: text } })
  fireEvent.blur(field)
}

test('one page without tabs: the release limits in their order, the delay, then the Usenet cache; Settings goes back to the queue', async () => {
  open()
  await row('Protocol')
  await row('Minimum Age (minutes)')
  await row('Usenet Cache Size')
  const names = [...document.querySelectorAll('.kow-set-name')].map((n) => n.textContent)
  expect(names).toEqual([
    'Minimum Age (minutes)', 'Retention (days)', 'Maximum Size (MB)', 'RSS Sync Interval (minutes)',
    'Protocol', 'Usenet Delay (minutes)', 'Torrent Delay (minutes)', 'No Delay for the Highest Quality', 'No Delay for a High Score',
    'Usenet Cache Size',
  ])
  expect(screen.queryByRole('tab')).toBeNull()
  expect(screen.getByRole('heading', { name: 'Downloads', level: 1 })).toBeInTheDocument()
  const toggle = screen.getByTitle('Downloads settings')
  expect(toggle).toHaveAttribute('aria-pressed', 'true')
  fireEvent.click(toggle)
  expect(await screen.findByText('Nothing is downloading.')).toBeInTheDocument()
  expect(screen.getByTitle('Downloads settings')).toHaveAttribute('aria-pressed', 'false')
})

test.each([
  ['Minimum Age (minutes)', 'KOWNIP_ACQUISITION_MINIMUM_AGE_MINUTES', 30],
  ['Retention (days)', 'KOWNIP_ACQUISITION_RETENTION_DAYS', 4000],
  ['Maximum Size (MB)', 'KOWNIP_ACQUISITION_MAXIMUM_SIZE_MB', 50000],
  ['RSS Sync Interval (minutes)', 'KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES', 0],
])('%s saves as a number', async (name, key, value) => {
  open()
  const it = await row(name)
  type(it.getByRole('textbox'), String(value))
  await waitFor(() => expect(sent).toEqual([{ method: 'PATCH', path: '/api/v1/admin/config', body: { [key]: value } }]))
  expect(await it.findByText('Saved')).toBeInTheDocument()
})

test('the Usenet cache is shown and typed as a size; 0 turns it off', async () => {
  open()
  const it = await row('Usenet Cache Size')
  expect(it.getByRole('textbox')).toHaveValue('8G')
  type(it.getByRole('textbox'), '8')
  expect(it.getByRole('alert')).toHaveTextContent('Use a size such as 512M or 2G.')
  expect(sent).toEqual([])
  for (const [text, value] of [['20G', 20 * 1024 ** 3], ['0', 0]] as const) {
    type(it.getByRole('textbox'), text)
    await waitFor(() => expect(sent.at(-1)?.body).toEqual({ KOWNIP_ACQUISITION_USENET_CACHE_BYTES: value }))
    expect(await it.findByText('Saved')).toBeInTheDocument()
  }
})

test('an RSS interval that is too short shows the refusal under its row', async () => {
  refusal = json(400, { error: { code: 'invalid_value', message: 'x', details: { key: 'KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES', reason: 'must be 0 (off) or at least 10' } } })
  open()
  const it = await row('RSS Sync Interval (minutes)')
  type(it.getByRole('textbox'), '5')
  expect(await it.findByRole('alert')).toHaveTextContent('This must be 0 (off) or at least 10')
})

test('a delay is saved with the rest of the profile as it is; a bad number is not sent', async () => {
  open()
  const it = await row('Usenet Delay (minutes)')
  type(it.getByRole('textbox'), '1.5')
  expect(it.getByRole('alert')).toHaveTextContent('Enter a whole number from 0 to 43,200.')
  expect(sent).toEqual([])
  type(it.getByRole('textbox'), '90')
  await waitFor(() => expect(sent).toEqual([{ method: 'PUT', path: '/api/v1/admin/delay-profiles/default', body: { ...INPUT, usenet_delay: 90 } }]))
  expect(await it.findByText('Saved')).toBeInTheDocument()
  expect(it.queryByRole('alert')).toBeNull()
})

test('the protocol choice sets the three protocol fields, and the delay of a protocol that is off cannot be changed', async () => {
  open()
  const it = await row('Protocol')
  fireEvent.click(it.getByRole('button', { name: 'Protocol: No preference' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Only Usenet' }))
  await waitFor(() => expect(sent.map((s) => s.body)).toEqual([{ ...INPUT, enable_torrent: false }]))
  expect(await it.findByRole('button', { name: 'Protocol: Only Usenet' })).toBeInTheDocument()
  expect((await row('Torrent Delay (minutes)')).getByRole('textbox')).toBeDisabled()
})

test('the score shows only while a high score skips the delay', async () => {
  open()
  const it = await row('No Delay for a High Score')
  expect(screen.queryByText('Score for No Delay')).toBeNull()
  fireEvent.click(it.getByRole('switch'))
  const score = await row('Score for No Delay')
  await waitFor(() => expect(score.getByRole('textbox')).toBeEnabled())
  type(score.getByRole('textbox'), '-50')
  await waitFor(() => expect(sent.map((s) => s.body)).toEqual([
    { ...INPUT, bypass_if_above_score: true },
    { ...INPUT, bypass_if_above_score: true, minimum_score: -50 },
  ]))
})

test('every protocol choice is read back as itself', () => {
  for (const choice of PROTOCOL_CHOICES) expect(protocolChoice({ ...PROFILE, preferred_protocol: null, ...choice.value })).toBe(choice)
  // A preference beside the only protocol says nothing more.
  expect(protocolChoice({ enable_usenet: true, enable_torrent: false, preferred_protocol: 'usenet' }).label).toBe('Only Usenet')
})

test('a waiting release says until when and why', () => {
  const now = new Date(2026, 11, 18, 12, 0)
  const at = (d: number, h: number) => new Date(2026, 11, d, h, 5).toISOString()
  expect(heldStatus({ reason: 'delay', due_at: at(18, 14), message: null }, now))
    .toEqual({ word: `Waiting until ${heldTime(at(18, 14), now)}`, tone: 'muted', detail: 'For a better release' })
  expect(heldStatus({ reason: 'minimum_age', due_at: at(18, 14), message: null }, now).detail).toBe('The post is too new')
  expect(heldStatus({ reason: 'retry', due_at: at(18, 14), message: 'SAB did not answer' }, now))
    .toEqual({ word: `Trying again at ${heldTime(at(18, 14), now)}`, tone: 'warning', detail: 'SAB did not answer' })
  expect(heldStatus({ reason: 'delay', due_at: at(18, 11), message: null }, now).word).toBe('Due now')
  expect(heldStatus({ reason: 'retry', due_at: at(18, 11), message: null }, now).word).toBe('Trying again now')
  // Another day names the day.
  expect(heldTime(at(19, 2), now)).toMatch(/^Tomorrow /)
  expect(heldTime(at(20, 2), now)).toContain('20')
})
