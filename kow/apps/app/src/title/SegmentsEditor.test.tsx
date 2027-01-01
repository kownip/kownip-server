import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { editWindow } from '../segments'
import type { SegmentFile } from '../queries/segments'
import { SegmentsDialog } from './SegmentsDialog'
import { moveEdge } from './SegmentsTrack'

const FILE: SegmentFile = {
  file_id: 'f1', duration_ms: 1_440_000, content_key: 'k', locked_kinds: [],
  segments: [{ kind: 'intro', start_ms: 30_000, end_ms: 70_000, final: false, source: 'fingerprint', confidence: 0.84, locked: false }],
  candidates: [
    { kind: 'intro', start_ms: 30_000, end_ms: 70_000, final: false, source: 'fingerprint', confidence: 0.84, stale: false },
    { kind: 'intro', start_ms: 32_000, end_ms: 75_000, final: false, source: 'introdb', confidence: 0.7, stale: false },
    { kind: 'intro', start_ms: 1_000, end_ms: 2_000, final: false, source: 'plex', confidence: 0.7, stale: true },
  ],
}

function fakeServer({ file = FILE, refuse = false } = {}) {
  const calls: { method: string; path: string; body?: unknown }[] = []
  const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0]!
    const method = init?.method ?? 'GET'
    if (method !== 'GET') {
      calls.push({ method, path, ...(init?.body ? { body: JSON.parse(String(init.body)) } : {}) })
      return refuse ? json(409, { error: { code: 'not_probed', message: 'no length' } }) : json(200, file)
    }
    if (path.endsWith('/files/f1')) return json(200, file)
    if (path === '/api/v1/jobs') return json(200, { items: [] })
    return json(200, { libraries: [], series: [] })
  }))
  return { calls }
}

const onClose = vi.fn()
async function openEditor(fileCount = 1) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}><AuthProvider><MemoryRouter><ToastProvider>
      <SegmentsDialog series={{ id: 's1', title: 'Ashfall' }} onClose={onClose}
        episode={{ id: 'e1', season: 1, name: 'S1 · E1 · Pilot', fileId: 'f1', fileCount }} />
    </ToastProvider></MemoryRouter></AuthProvider></QueryClientProvider>,
  )
  const button = await screen.findByRole('button', { name: /^(Change|Set) Times$/ })
  await waitFor(() => expect(button).toBeEnabled())
  fireEvent.click(button)
  await screen.findByRole('dialog', { name: 'Change Times' })
}
const save = () => fireEvent.click(screen.getByRole('button', { name: 'Save' }))
beforeEach(() => { onClose.mockClear() })
beforeEach(() => {  })
afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks() })

test('it shows the times and every mark that kownip already has, and starts no check', async () => {
  const { calls } = fakeServer()
  await openEditor()
  expect(screen.getByRole('textbox', { name: 'Start' })).toHaveValue('0:30')
  expect(screen.getByRole('textbox', { name: 'End' })).toHaveValue('1:10')
  expect(document.querySelector('.sge-state')).toHaveTextContent('Found By kownip')
  // The one of an older version of the file is left out.
  expect(screen.getByText('Audio Match, 84% sure')).toBeInTheDocument()
  expect(screen.getByText('IntroDB, 70% sure')).toBeInTheDocument()
  expect(screen.queryByText(/Plex/)).toBeNull()
  expect(screen.getByText('In Use')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled()
  expect(calls).toEqual([])
})

test('dragging the left edge changes the Start field at once', async () => {
  fakeServer()
  await openEditor()
  const edge = screen.getByRole('slider', { name: 'Start' })
  const track = edge.closest('.sgt-track')!
  vi.spyOn(track, 'getBoundingClientRect').mockReturnValue({ left: 0, width: 360, top: 0, right: 360, bottom: 10, height: 10, x: 0, y: 0, toJSON: () => ({}) })
  edge.setPointerCapture = vi.fn()
  fireEvent.pointerDown(edge, { button: 0, clientX: 30, pointerId: 1 })
  fireEvent.pointerMove(edge, { clientX: 20, pointerId: 1 })
  expect(screen.getByRole('textbox', { name: 'Start' })).toHaveValue('0:20')
  fireEvent.pointerMove(edge, { clientX: 12, pointerId: 1 })
  expect(screen.getByRole('textbox', { name: 'Start' })).toHaveValue('0:12')
})

test('an edge moves with the arrow keys, and Save sends only the kind that changed', async () => {
  const { calls } = fakeServer()
  await openEditor()
  fireEvent.keyDown(screen.getByRole('slider', { name: 'Start' }), { key: 'ArrowRight' })
  fireEvent.keyDown(screen.getByRole('slider', { name: 'End' }), { key: 'ArrowRight', shiftKey: true })
  expect(screen.getByRole('textbox', { name: 'Start' })).toHaveValue('0:31')
  expect(screen.getByRole('slider', { name: 'End' })).toHaveAttribute('aria-valuetext', '1:20')
  save()
  await waitFor(() => expect(calls).toEqual([{
    method: 'PUT', path: '/api/v1/admin/segments/files/f1/intro', body: { spans: [{ start_ms: 31_000, end_ms: 80_000, final: false }] },
  }]))
  expect(await screen.findByRole('dialog', { name: 'Intro/Credits' })).toBeInTheDocument()
  expect(onClose).not.toHaveBeenCalled()
})

test('Use takes a mark; credits added run to the end; both kinds are saved', async () => {
  const { calls } = fakeServer()
  await openEditor()
  fireEvent.click(screen.getByRole('button', { name: 'Use IntroDB' }))
  expect(screen.getByRole('textbox', { name: 'End' })).toHaveValue('1:15')
  fireEvent.click(screen.getByRole('tab', { name: 'Credits' }))
  expect(screen.getByText('kownip has not found credits in this episode.')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Add Credits' }))
  expect(screen.getByRole('slider', { name: 'End' })).toHaveAttribute('aria-valuetext', 'The end')
  save()
  await waitFor(() => expect(calls.map((c) => c.body)).toEqual([
    { spans: [{ start_ms: 32_000, end_ms: 75_000, final: false }] },
    { spans: [{ start_ms: 1_380_000, end_ms: null, final: true }] },
  ]))
})

test('the buttons by the times move them a second, and a clip shows its length', async () => {
  const { calls } = fakeServer()
  await openEditor()
  fireEvent.click(screen.getByRole('button', { name: 'Start 1 second earlier' }))
  fireEvent.click(screen.getByRole('button', { name: 'End 1 second later' }))
  expect(screen.getByRole('textbox', { name: 'Start' })).toHaveValue('0:29')
  expect(screen.getByRole('textbox', { name: 'End' })).toHaveValue('1:11')
  expect(document.querySelector('.sgt-clip')).toHaveTextContent('Intro · 42 s')
  save()
  await waitFor(() => expect(calls.map((c) => c.body)).toEqual([{ spans: [{ start_ms: 29_000, end_ms: 71_000, final: false }] }]))
})

test('Save is off until something changes, and off again when the change is undone', async () => {
  fakeServer()
  await openEditor()
  const saveButton = screen.getByRole('button', { name: 'Save' })
  expect(saveButton).toBeDisabled()
  fireEvent.click(screen.getByRole('button', { name: 'Start 1 second later' }))
  expect(saveButton).toBeEnabled()
  fireEvent.click(screen.getByRole('button', { name: 'Start 1 second earlier' }))
  expect(saveButton).toBeDisabled()
  fireEvent.click(screen.getByRole('tab', { name: 'Credits' }))
  expect(saveButton).toBeDisabled()
})

test('No intro here saves an empty list, and Back to automatic undoes it', async () => {
  const { calls } = fakeServer()
  await openEditor()
  fireEvent.click(screen.getByRole('button', { name: 'No Intro Here' }))
  expect(screen.getByText('Players show no skip button for the intro.')).toBeInTheDocument()
  expect(screen.queryByRole('slider')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Back to Automatic' }))
  expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled()
  fireEvent.click(screen.getByRole('button', { name: 'No Intro Here' }))
  save()
  await waitFor(() => expect(calls.map((c) => c.body)).toEqual([{ spans: [] }]))
})

test('times set by hand go back to automatic with a delete', async () => {
  const { calls } = fakeServer({ file: { ...FILE, locked_kinds: ['intro'], segments: [{ ...FILE.segments[0]!, source: 'manual', start_ms: 5_000, locked: true }] } })
  await openEditor()
  fireEvent.click(screen.getByRole('button', { name: 'Back to Automatic' }))
  expect(screen.getByText('kownip decides the times when you save.')).toBeInTheDocument()
  save()
  await waitFor(() => expect(calls).toEqual([{ method: 'DELETE', path: '/api/v1/admin/segments/files/f1/intro' }]))
})

test('a wrong time and a refusal stay in the editor', async () => {
  const { calls } = fakeServer({ refuse: true })
  await openEditor()
  fireEvent.change(screen.getByRole('textbox', { name: 'End' }), { target: { value: '0:10' } })
  save()
  expect(await screen.findByText('The end must come after the start.')).toBeInTheDocument()
  expect(calls).toEqual([])
  fireEvent.change(screen.getByRole('textbox', { name: 'End' }), { target: { value: '1:00' } })
  save()
  expect(await screen.findByText(/does not know the length of this video yet/)).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Save' })).toBeEnabled()
})

test('several versions are named, and Escape goes back to the times', async () => {
  fakeServer()
  await openEditor(2)
  expect(screen.getByText(/This episode has 2 versions/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Back to Intro and Credits' }))
  expect(await screen.findByRole('dialog', { name: 'Intro/Credits' })).toBeInTheDocument()
})

test('two fingers moving apart zoom the timeline in, and together zoom it out', async () => {
  fakeServer()
  await openEditor()
  const scroll = document.querySelector('.sgt-scroll')!
  const zoom = () => document.querySelector('.sgt-zoom')!.textContent
  const start = zoom()
  const finger = (type: string, id: number, x: number) => fireEvent(scroll, Object.assign(new Event(type, { bubbles: true }), { pointerId: id, pointerType: 'touch', clientX: x, clientY: 0 }))
  finger('pointerdown', 1, 100); finger('pointerdown', 2, 200)
  finger('pointermove', 2, 300)
  expect(zoom()).toBe(`${Number(start!.replace('×', '')) * 2}×`)
  finger('pointerup', 1, 100); finger('pointerup', 2, 300)
  finger('pointerdown', 1, 100); finger('pointerdown', 2, 300)
  finger('pointermove', 2, 150)
  expect(zoom()).toBe(start)
})

test('Reset zoom goes back to 1×, and is off there', async () => {
  fakeServer()
  await openEditor()
  const reset = screen.getByRole('button', { name: 'Reset Zoom' })
  fireEvent.click(screen.getByRole('button', { name: 'Zoom in' }))
  expect(document.querySelector('.sgt-zoom')).not.toHaveTextContent('1×')
  expect(reset).toBeEnabled()
  fireEvent.click(reset)
  expect(document.querySelector('.sgt-zoom')).toHaveTextContent('1×')
  expect(reset).toBeDisabled()
})

test('moveEdge keeps the order of the edges and stays in the window', () => {
  const window = { start_ms: 0, len_ms: 100_000 }
  expect(moveEdge({ start: 10_000, end: 20_000 }, 'start', 50_000, window)).toEqual({ start: 19_000, end: 20_000 })
  expect(moveEdge({ start: 10_000, end: 20_000 }, 'end', 500_000, window)).toEqual({ start: 10_000, end: 100_000 })
  expect(moveEdge({ start: 10_000, end: 20_000 }, 'start', -5, window)).toEqual({ start: 0, end: 20_000 })
})

test('editWindow is where moss looks, and grows to every known time up to 20 minutes', () => {
  expect(editWindow(FILE, 'intro')).toEqual({ start_ms: 0, len_ms: 360_000 })
  expect(editWindow(FILE, 'credits')).toEqual({ start_ms: 1_140_000, len_ms: 300_000 })
  const late = { ...FILE, segments: [{ ...FILE.segments[0]!, start_ms: 500_000, end_ms: 560_000 }] }
  expect(editWindow(late, 'intro')).toEqual({ start_ms: 0, len_ms: 575_000 })
  const far = { ...FILE, duration_ms: 7_200_000, segments: [{ ...FILE.segments[0]!, start_ms: 3_000_000, end_ms: 3_060_000 }] }
  expect(editWindow(far, 'intro')).toEqual({ start_ms: 2_430_000, len_ms: 1_200_000 })
})
