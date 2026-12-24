import { MemoryRouter } from 'react-router'
import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { ImportDialog } from './RuleTransfer'
import type { RuleFileFormat, RuleFileKind, RuleFileReading } from '../api/queries/ruleFiles'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const reading = (over: Partial<RuleFileReading>): RuleFileReading => ({ kind: 'custom-formats', app: null, needs_app: false, formats: [], profiles: [], qualities: [], notes: [], ...over })
const format = (name: string, over: Partial<RuleFileFormat> = {}): RuleFileFormat => ({
  ref: `file:${name}`, name, state: 'new', existing_id: null, guide_id: null, free_name: null, needs_choice: false, source: [], notes: [], format: { name, conditions: [{ type: 'title', pattern: 'a' }] }, ...over,
})

/** The dialog with a moss that gives these readings in turn. */
function open(readings: RuleFileReading[], kind: RuleFileKind = 'custom-formats', refuse?: { status: number; error: unknown }) {
  const sent: { path: string; body: Record<string, unknown> }[] = []
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    sent.push({ path: url.split('?')[0]!, body: JSON.parse(String(init?.body)) })
    if (url.includes('readings')) return new Response(JSON.stringify(readings.shift()), { status: 200 })
    if (refuse) return new Response(JSON.stringify({ error: refuse.error }), { status: refuse.status })
    return new Response(JSON.stringify({ formats: 1, profiles: 1, qualities: 0 }), { status: 200 })
  }))
  const onSaved = vi.fn()
  const onFormat = vi.fn()
  render(
    <MemoryRouter><QueryClientProvider client={new QueryClient()}>
      <ImportDialog kind={kind} onClose={() => {}} onSaved={onSaved} onFormat={onFormat} />
    </QueryClientProvider></MemoryRouter>,
  )
  fireEvent.change(screen.getByRole('textbox', { name: 'File as JSON' }), { target: { value: '{}' } })
  fireEvent.click(button('Continue'))
  return { sent, onSaved, onFormat }
}
const button = (name: string | RegExp) => screen.getByRole('button', { name })

test('it asks which app a file is from only when moss cannot tell, and sends the answer', async () => {
  const { sent, onFormat } = open([reading({ needs_app: true }), reading({ app: 'radarr', formats: [format('WEB')] })])
  const ask = await screen.findByRole('group', { name: 'Which app is this from?' })
  expect(button('Continue')).toBeDisabled()
  fireEvent.click(within(ask).getByRole('button', { name: 'Radarr' }))
  await waitFor(() => expect(onFormat).toHaveBeenCalledWith(expect.objectContaining({ name: 'WEB' })))
  expect(sent.map((s) => s.body.app)).toEqual([undefined, 'radarr'])
})

test('a format with something left out shows the report first, then opens in the editor', async () => {
  const { onFormat } = open([reading({ app: 'sonarr', formats: [format('HDR', { notes: [{ code: 'pattern', text: 'Its pattern is longer than 500 characters.', condition: 'Not SDR' }] })] })])
  expect(await screen.findByText('Its pattern is longer than 500 characters.', { exact: false })).toBeInTheDocument()
  expect(screen.getByText('Not SDR')).toBeInTheDocument()
  expect(screen.getByText(/This file is from Sonarr/)).toBeInTheDocument()
  expect(onFormat).not.toHaveBeenCalled()
  fireEvent.click(button('Open in the editor'))
  expect(onFormat).toHaveBeenCalledWith(expect.objectContaining({ name: 'HDR' }))
})

test('a format that cannot be imported says why and offers nothing to add', async () => {
  open([reading({ app: 'sonarr', formats: [format('HDR', { state: 'left_out', format: null, notes: [{ code: 'format_left_out', text: 'The format is left out.', condition: null }] })] })])
  expect(await screen.findByText('There is nothing in it to add.', { exact: false })).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: /^Add|Open in/ })).not.toBeInTheDocument()
})

test('several formats are listed, a marked one needs a choice, and one request adds them', async () => {
  const { sent, onSaved } = open([reading({
    formats: [
      format('A'),
      format('B', { needs_choice: true, source: ['Quality modifier is Regional'] }),
      format('C', { state: 'clash', existing_id: 'id-c', free_name: 'C (2)' }),
    ],
  })])
  expect(await screen.findByText(/Quality modifier is Regional/)).toBeInTheDocument()
  expect(button('Add 1 custom format')).toBeDisabled()
  fireEvent.click(button(/What to do with B/))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Leave out' }))
  fireEvent.click(button(/What to do with C/))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Add as “C (2)”' }))
  fireEvent.click(button('Add 2 custom formats'))
  await waitFor(() => expect(onSaved).toHaveBeenCalled())
  expect(sent.at(-1)!.path).toBe('/api/v1/admin/rule-file-imports')
  expect((sent.at(-1)!.body.formats as { format: { name: string } }[]).map((f) => f.format.name)).toEqual(['A', 'C (2)'])
})

test('a refused save stays open and says which name is taken', async () => {
  const profile = { name: 'HD', items: [{ qualities: ['sdtv'], allowed: true }], cutoff: 0, upgrade_allowed: true, scores: [] }
  const { onSaved } = open([reading({ kind: 'quality-profiles', profiles: [{ name: 'HD', guide_id: null, profile, notes: [] }] })], 'quality-profiles',
    { status: 409, error: { code: 'profile_name_taken', message: 'x', details: { field: 'name', name: 'HD' } } })
  fireEvent.click(await screen.findByRole('button', { name: 'Add 1 quality profile' }))
  expect((await screen.findByRole('alert')).textContent).toBe('Another profile has the name HD. Choose another name.')
  expect(onSaved).not.toHaveBeenCalled()
  // A profile needs a name.
  fireEvent.change(screen.getByRole('textbox', { name: 'Name for HD' }), { target: { value: ' ' } })
  expect(button('Add 1 quality profile')).toBeDisabled()
})

test('a chosen file is read at once', async () => {
  const { sent } = open([reading({ needs_app: true }), reading({ formats: [format('A'), format('B')] })])
  await screen.findByRole('group', { name: 'Which app is this from?' })
  const input = document.querySelector<HTMLInputElement>('input[type="file"]')!
  fireEvent.change(input, { target: { files: [new File(['{"a":1}'], 'formats.json', { type: 'application/json' })] } })
  expect(await screen.findByText('A')).toBeInTheDocument()
  expect(sent.at(-1)!.body).toEqual({ kind: 'custom-formats', text: '{"a":1}' })
})

test.each(['custom-formats', 'quality-profiles', 'quality-definitions'] as const)('the empty box shows an example of %s and does not take the focus', (kind) => {
  render(
    <MemoryRouter><QueryClientProvider client={new QueryClient()}>
      <ImportDialog kind={kind} onClose={() => {}} onSaved={() => {}} />
    </QueryClientProvider></MemoryRouter>,
  )
  const box = screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'File as JSON' })
  expect(box).toHaveValue('')
  expect(JSON.parse(box.placeholder)).toMatchObject({ kownip: kind, version: 1 })
  // The example goes away with the focus, so the dialog must not open with it there.
  expect(box).not.toHaveFocus()
  expect(button('Continue')).toBeDisabled()
})
