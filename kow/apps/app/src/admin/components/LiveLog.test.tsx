import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { LiveLogPanel } from './LiveLog'
import type { LogTarget } from '../api/queries/logStream'

const STREAM = '/api/v1/admin/queue/logs/stream'

/** An open event stream that the test writes to. */
function openStream() {
  let controller!: ReadableStreamDefaultController<Uint8Array>
  const response = new Response(new ReadableStream<Uint8Array>({ start(value) { controller = value } }), { headers: { 'Content-Type': 'text/event-stream' } })
  return {
    response,
    send(...messages: string[]) {
      const lines = messages.map((message) => `event: log\ndata: ${JSON.stringify({ time: '2026-01-01T00:00:00Z', level: 'info', message, kind: 'probe', key: 'f-1@9' })}\n\n`)
      controller.enqueue(new TextEncoder().encode(lines.join('')))
    },
  }
}

const panel = (target: LogTarget, key: string) => <LiveLogPanel key={key} bare title="Live Log" target={target} />

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('another target closes the old stream and shows the new one from its first line, also after Clear', async () => {
  const all = openStream()
  const one = openStream()
  const fetchMock = vi.fn<typeof fetch>(async (url) => (String(url) === STREAM ? all.response : one.response))
  vi.stubGlobal('fetch', fetchMock)
  const { rerender } = render(panel({ type: 'all' }, 'all'))
  expect(await screen.findByText('Live')).toBeInTheDocument()
  all.send('all first', 'all second')
  expect(await screen.findByText('all second')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Clear' }))
  expect(screen.queryByText('all second')).toBeNull()

  rerender(panel({ type: 'task', id: 'task/one' }, 'task'))
  await waitFor(() => expect(fetchMock.mock.calls.map(([url]) => String(url))).toEqual([STREAM, `${STREAM}?task=task%2Fone`]))
  expect(fetchMock.mock.calls[0]?.[1]?.signal?.aborted).toBe(true)
  one.send('one first')
  expect(await screen.findByText('one first')).toBeInTheDocument()
  expect(screen.getAllByRole('listitem')).toHaveLength(1)
})

test('a line says what kind of task wrote it in words, not with its code', async () => {
  const all = openStream()
  vi.stubGlobal('fetch', vi.fn(async () => all.response))
  render(panel({ type: 'all' }, 'all'))
  all.send('hello')
  const line = (await screen.findByText('hello')).closest('li')!
  expect(line).toHaveTextContent('Read a file')
  expect(line).not.toHaveTextContent(/probe|f-1@9/)
})

test('the level filter hides the lines below it', async () => {
  const all = openStream()
  vi.stubGlobal('fetch', vi.fn(async () => all.response))
  render(panel({ type: 'all' }, 'all'))
  all.send('hello')
  expect(await screen.findByText('hello')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Lowest Level: Info and up' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Warn and up' }))
  expect(screen.queryByText('hello')).toBeNull()
  expect(screen.getByRole('button', { name: 'Lowest Level: Warn and up' })).toBeInTheDocument()
})
