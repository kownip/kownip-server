import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import type { ReactNode } from 'react'
import { AuthProvider } from '../api/auth'
import { ApiError } from '../api/request'
import { describeError } from '../api/errors'
import { ToastProvider, useErrorToast } from '../hooks/useToast'
import { ErrorDialog } from './ErrorDialog'
import { ErrorPanel } from './ErrorPanel'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

const failed = (requestId?: string) =>
  describeError(new ApiError(500, 'internal', 'internal error', undefined, undefined, { requestId }), "Couldn't load the movie")

/** Answers `/auth/me` as `user` and records every other call. */
function server(user: { is_admin: boolean }, issue?: () => Response) {
  const calls: { url: string; body?: string }[] = []
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    calls.push({ url, body: init?.body as string | undefined })
    if (url.endsWith('/api/v1/auth/me')) return Response.json({ id: 'u1', username: 'ann', display_name: 'Ann', ...user })
    if (url.endsWith('/api/v1/issues')) return issue ? issue() : Response.json({ id: 'i1', updated: false }, { status: 201 })
    if (url.includes('/diagnostics/report')) return Response.json({ generated_at: '2026-01-01T00:00:00Z', sections: [], text: '# kownip troubleshooting report\nserver rows' })
    return new Response('', { status: 404 })
  }))
  return calls
}

function signedIn(children: ReactNode) {
  return (
    <QueryClientProvider client={new QueryClient()}>
      <AuthProvider>{children}</AuthProvider>
    </QueryClientProvider>
  )
}

test('a user sends the error with a note and sees what is sent', async () => {
  const calls = server({ is_admin: false })
  const done = vi.fn()
  render(signedIn(<ErrorDialog error={failed('req-1')} onClose={() => {}} onDone={done} />))
  await waitFor(() => expect(calls.some((c) => c.url.endsWith('/auth/me'))).toBe(true))
  fireEvent.click(screen.getByRole('button', { name: 'Send to admin' }))
  expect(screen.getByText('What is sent')).toBeInTheDocument()
  fireEvent.change(screen.getByRole('textbox', { name: /Note/ }), { target: { value: 'I pressed play' } })
  fireEvent.click(screen.getByRole('button', { name: 'Send' }))
  await waitFor(() => expect(done).toHaveBeenCalledWith('Sent to the admin.'))
  const sent = JSON.parse(calls.find((c) => c.url.endsWith('/api/v1/issues'))?.body ?? '{}')
  expect(sent).toMatchObject({ request_id: 'req-1', note: 'I pressed play' })
  expect(sent.client.message).toContain('The server had a problem')
})

test('an error the browser met on its own is sent with what kow knows and no request id', async () => {
  const calls = server({ is_admin: false })
  const done = vi.fn()
  const error = { title: "Can't play this", message: 'The browser could not decode the video.', kind: 'unknown' as const, at: new Date(), context: ['item: m1', 'stream: mode transcode'] }
  render(signedIn(<ErrorDialog error={error} onClose={() => {}} onDone={done} />))
  expect(screen.queryByText(/cannot be sent to the admin/)).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'View report' }))
  expect(screen.getByText(/stream: mode transcode/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Back' }))
  fireEvent.click(screen.getByRole('button', { name: 'Send to admin' }))
  fireEvent.click(screen.getByRole('button', { name: 'Send' }))
  await waitFor(() => expect(done).toHaveBeenCalledWith('Sent to the admin.'))
  const sent = JSON.parse(calls.find((c) => c.url.endsWith('/api/v1/issues'))?.body ?? '{}')
  expect(sent.request_id).toBeUndefined()
  expect(sent.client).toMatchObject({ message: 'The browser could not decode the video.', details: 'item: m1\nstream: mode transcode' })
})

test('an admin sees Save as issue and the server log in the report', async () => {
  server({ is_admin: true })
  render(signedIn(<ErrorDialog error={failed('req-1')} onClose={() => {}} />))
  expect(await screen.findByRole('button', { name: 'Save as issue' })).toBeEnabled()
  fireEvent.click(screen.getByRole('button', { name: 'View report' }))
  expect(await screen.findByText(/server rows/)).toBeInTheDocument()
  expect(screen.getByText(/request id: req-1/)).toBeInTheDocument()
})

test('a rate-limited send shows the wait', async () => {
  server({ is_admin: false }, () =>
    Response.json({ error: { code: 'rate_limited', message: 'too many', request_id: 'x' } }, { status: 429, headers: { 'Retry-After': '600' } }),
  )
  render(signedIn(<ErrorDialog error={failed('req-1')} onClose={() => {}} />))
  fireEvent.click(screen.getByRole('button', { name: 'Send to admin' }))
  fireEvent.click(screen.getByRole('button', { name: 'Send' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Wait 10 minutes')
})

function Fails() {
  const showError = useErrorToast()
  return <button type="button" onClick={() => showError(new ApiError(500, 'internal', 'x', undefined, undefined, { requestId: 'r9' }), "Couldn't save")}>fail</button>
}

test('an error toast has Details, stays while hovered and opens the dialog', () => {
  vi.useFakeTimers()
  render(<ToastProvider><Fails /></ToastProvider>)
  fireEvent.click(screen.getByRole('button', { name: 'fail' }))
  const toast = screen.getByRole('status')
  expect(toast).toHaveTextContent("Couldn't save.")
  fireEvent.mouseEnter(toast)
  act(() => { vi.advanceTimersByTime(20_000) })
  expect(screen.getByRole('button', { name: 'Details' })).toBeInTheDocument()
  fireEvent.mouseLeave(toast)
  fireEvent.click(screen.getByRole('button', { name: 'Details' }))
  expect(screen.getByRole('alertdialog', { name: "Couldn't save" })).toHaveTextContent('r9')
  act(() => { vi.advanceTimersByTime(9000) })
  expect(screen.queryByRole('button', { name: 'Details' })).toBeNull()
})

test('the error panel retries and opens the details', () => {
  const retry = vi.fn()
  render(<ToastProvider><ErrorPanel error={new ApiError(500, 'internal', 'x', undefined, undefined, { requestId: 'r2' })} title="Couldn't load the queue" onRetry={retry} /></ToastProvider>)
  expect(screen.getByRole('alert')).toHaveTextContent("Couldn't load the queue")
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
  expect(retry).toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Details' }))
  expect(screen.getByRole('alertdialog')).toHaveTextContent('r2')
})
