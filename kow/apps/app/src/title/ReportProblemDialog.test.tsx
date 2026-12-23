import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { ReportProblemDialog } from './ReportProblemDialog'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

function server() {
  const calls: { url: string; body?: string }[] = []
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    calls.push({ url, body: init?.body as string | undefined })
    if (url.endsWith('/api/v1/auth/me')) return Response.json({ id: 'u1', username: 'ann', display_name: 'Ann', is_admin: false })
    if (url.endsWith('/api/v1/issues')) return Response.json({ id: 'i1', updated: false }, { status: 201 })
    return new Response('', { status: 404 })
  }))
  return calls
}

const open = (kind: 'movie' | 'series' | 'episode', onClose = () => {}) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter><AuthProvider><ToastProvider><ReportProblemDialog kind={kind} id="e7" name="Show · S1 E2 · Pilot" onClose={onClose} /></ToastProvider></AuthProvider></MemoryRouter>
    </QueryClientProvider>,
  )

test('a viewer picks the problem, adds a note and sends it with the title', async () => {
  const calls = server()
  const onClose = vi.fn()
  open('episode', onClose)
  const send = screen.getByRole('button', { name: 'Send' })
  expect(send).toBeDisabled()
  fireEvent.click(screen.getByRole('radio', { name: /The subtitles are wrong or missing/ }))
  fireEvent.change(screen.getByRole('textbox', { name: /Note/ }), { target: { value: 'English shows Spanish' } })
  fireEvent.click(send)
  await waitFor(() => expect(onClose).toHaveBeenCalled())
  const sent = JSON.parse(calls.find((c) => c.url.endsWith('/api/v1/issues'))?.body ?? '{}')
  expect(sent).toMatchObject({ item_id: 'e7', note: 'English shows Spanish', client: { message: 'The subtitles are wrong or missing' } })
  expect(sent.request_id).toBeUndefined()
  expect(sent.client.details).toContain('problem: subtitles')
  expect(await screen.findByText('Sent to the admin.')).toBeInTheDocument()
})

test('Something else needs a note', () => {
  server()
  open('movie')
  fireEvent.click(screen.getByRole('radio', { name: /Something else/ }))
  expect(screen.getByRole('button', { name: 'Send' })).toBeDisabled()
  fireEvent.change(screen.getByRole('textbox', { name: /Note/ }), { target: { value: 'The trailer plays instead' } })
  expect(screen.getByRole('button', { name: 'Send' })).toBeEnabled()
})

test('a series offers the problems a series can have', () => {
  server()
  open('series')
  expect(screen.getAllByRole('radio').map((r) => r.closest('label')?.querySelector('.kow-choice-label')?.textContent)).toEqual([
    'Episodes are missing',
    'The title, poster or details are wrong',
    'Something else',
  ])
})

test('What is sent opens and closes', () => {
  server()
  open('series')
  const toggle = screen.getByRole('button', { name: 'What is sent' })
  const list = screen.getByText('The title and its files').closest('.kow-collapse')
  expect(toggle).toHaveAttribute('aria-expanded', 'false')
  expect(list).toHaveAttribute('inert')
  fireEvent.click(toggle)
  expect(toggle).toHaveAttribute('aria-expanded', 'true')
  expect(list).not.toHaveAttribute('inert')
})

test('Cancel closes an untouched report at once, and asks once a note is typed', () => {
  server()
  const onClose = vi.fn()
  open('movie', onClose)
  fireEvent.change(screen.getByRole('textbox', { name: /Note/ }), { target: { value: 'The sound is late' } })
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(onClose).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Keep editing' }))
  expect(screen.getByRole('textbox', { name: /Note/ })).toHaveValue('The sound is late')
  fireEvent.change(screen.getByRole('textbox', { name: /Note/ }), { target: { value: '' } })
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(onClose).toHaveBeenCalledOnce()
})
