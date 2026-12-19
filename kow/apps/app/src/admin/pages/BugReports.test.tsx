import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react'
import { Route } from 'react-router'
import { ToastProvider } from '@kow/shared'
import { app } from '../../bug-reports/testApp'
import { bugServer, ticket } from '../../bug-reports/testServer'
import BugReport from './BugReport'
import BugReports from './BugReports'

let server: ReturnType<typeof bugServer>
beforeEach(() => { localStorage.clear(); server = bugServer() })
afterEach(() => { cleanup(); vi.unstubAllGlobals(); localStorage.clear() })

const open = (at: string) => app(at, (
  <>
    <Route path="/admin/bug-reports" element={<ToastProvider><BugReports /></ToastProvider>} />
    <Route path="/admin/bug-reports/:id" element={<ToastProvider><BugReport /></ToastProvider>} />
  </>
))
const type = (field: HTMLElement, value: string) => fireEvent.change(field, { target: { value } })

test('the page lists open and done reports, and its switch hides the button', async () => {
  server.tickets = [
    ticket('t1', 1),
    ticket('t2', 2, { status: 'done' }),
    ticket('t3', 3, { messages: [{ id: 'm', author: { id: 'u1', name: 'Ann' }, at: '2026-12-19T10:00:00Z', text: '', images: ['shot.png'] }] }),
  ]
  open('/admin/bug-reports')
  const list = await screen.findByRole('list', { name: 'Bug reports' })
  expect(within(list).getAllByRole('link').map((link) => link.getAttribute('href'))).toEqual(['/admin/bug-reports/t1', '/admin/bug-reports/t3'])
  expect(list.querySelector('img')).toHaveAttribute('src', '/api/v1/admin/bug-reports/t3/images/shot.png')
  fireEvent.click(screen.getByRole('tab', { name: /Done/ }))
  expect(await screen.findByText('Bug 2')).toBeInTheDocument()
  expect(screen.queryByText('Bug 1')).toBeNull()

  fireEvent.click(screen.getByRole('switch', { name: 'Show bug button' }))
  expect(screen.queryByRole('button', { name: /^Report a bug/ })).toBeNull()
  // The page's own button still opens the form.
  fireEvent.click(screen.getByRole('button', { name: 'New report' }))
  expect(await screen.findByRole('dialog', { name: 'Report a bug' })).toBeInTheDocument()
})

test('an empty list and a failed one say so', async () => {
  open('/admin/bug-reports')
  expect(await screen.findByText(/No open bug reports/)).toBeInTheDocument()
  cleanup()
  open('/admin/bug-reports/gone')
  expect(await screen.findByText(/This bug report does not exist/)).toBeInTheDocument()
})

test('a ticket is a thread: answer it, mark it done, rename it, open an image, delete it', async () => {
  server.tickets = [ticket('t1', 1, { messages: [{ id: 'm', author: { id: 'u9', name: 'Bo' }, at: '2026-12-19T10:00:00Z', text: 'It is broken', images: ['shot.png'] }] })]
  open('/admin/bug-reports/t1')
  const thread = await screen.findByRole('list', { name: 'Messages' })
  expect(within(thread).getByText('It is broken')).toBeInTheDocument()
  expect(screen.getByRole('link', { name: '/title/7' })).toHaveAttribute('href', '/title/7')
  expect(screen.getByText('Chrome')).toBeInTheDocument()

  fireEvent.click(within(thread).getByRole('button', { name: 'Open image 1' }))
  const large = await screen.findByRole('dialog', { name: 'Image' })
  expect(within(large).getByRole('img')).toHaveAttribute('src', '/api/v1/admin/bug-reports/t1/images/shot.png')
  fireEvent.click(within(large).getByRole('button', { name: 'Close' }))

  const field = screen.getByRole('textbox', { name: 'Message' })
  await waitFor(() => expect(field).not.toHaveAttribute('readonly'))
  type(field, 'Fixed now')
  fireEvent.click(screen.getByRole('button', { name: 'Send' }))
  expect(await within(thread).findByText('Fixed now')).toBeInTheDocument()
  expect(field).toHaveValue('')

  fireEvent.click(screen.getByRole('button', { name: 'Mark done' }))
  expect(await screen.findByRole('button', { name: 'Reopen' })).toBeInTheDocument()
  expect(server.tickets[0]!.status).toBe('done')

  fireEvent.click(screen.getByRole('button', { name: 'Change the title' }))
  type(screen.getByRole('textbox', { name: 'Title' }), 'Better title')
  fireEvent.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('heading', { name: 'Better title' })).toBeInTheDocument()

  fireEvent.click(screen.getByRole('button', { name: 'Delete' }))
  fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(screen.getByLabelText('address')).toHaveTextContent(/^\/admin\/bug-reports$/))
  expect(server.tickets).toHaveLength(0)
})
