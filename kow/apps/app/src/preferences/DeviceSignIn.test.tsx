import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { ToastProvider } from '@kow/shared'
import { DeviceSignIn } from './DeviceSignIn'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const json = (status: number, body?: unknown, headers?: Record<string, string>) =>
  new Response(body === undefined ? null : JSON.stringify(body), { status, headers })
const refused = (status: number, code: string, headers?: Record<string, string>) => json(status, { error: { code, message: code } }, headers)
const waiting = {
  state: 'pending', code: '123456', app_name: 'Infuse', app_version: '8.1', device_id: 'tv-1', device_name: 'Living room TV',
  created_at: '2026-12-14T10:00:00Z', expires_at: '2026-12-14T10:10:00Z',
}
const view = () => render(<ToastProvider><DeviceSignIn /></ToastProvider>)
const typeCode = (code: string) => fireEvent.change(screen.getByLabelText('Code'), { target: { value: code } })

test('keeps only digits and waits for six of them', () => {
  vi.stubGlobal('fetch', vi.fn())
  view()
  typeCode('12a3 45')
  expect(screen.getByLabelText('Code')).toHaveValue('12345')
  expect(screen.getByRole('button', { name: 'Continue' })).toBeDisabled()
  typeCode('1234567')
  expect(screen.getByLabelText('Code')).toHaveValue('123456')
  expect(screen.getByRole('button', { name: 'Continue' })).toBeEnabled()
})

test('a code from a link fills the field, and nothing is sent until the person continues', async () => {
  const fetchMock = vi.fn(async () => json(200, waiting))
  vi.stubGlobal('fetch', fetchMock)
  render(<ToastProvider><DeviceSignIn linkedCode="123456" /></ToastProvider>)
  expect(screen.getByLabelText('Code')).toHaveValue('123456')
  expect(screen.getByText(/If someone sent you this link, close this page/)).toBeInTheDocument()
  expect(fetchMock).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Continue' }))
  expect(await screen.findByRole('button', { name: 'Approve' })).toBeInTheDocument()
  expect(screen.getByText(/shows the code/)).toHaveTextContent('that device shows the code 123456. If someone sent you the code or a link, choose Deny')
  // It read which device waits, and approved nothing.
  expect(fetchMock.mock.calls).toEqual([['/api/v1/me/device-sign-in/123456', expect.not.objectContaining({ method: 'POST' })]])
})

test('after the answer, the page of a link asks for a code again', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => json(200, waiting)))
  render(<ToastProvider><DeviceSignIn linkedCode="123456" /></ToastProvider>)
  fireEvent.click(screen.getByRole('button', { name: 'Continue' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Back' }))
  expect(screen.getByLabelText('Code')).toHaveValue('')
  expect(screen.getByText(/type the code that it shows/)).toBeInTheDocument()
})

test('a link keeps only the digits of its code', () => {
  vi.stubGlobal('fetch', vi.fn())
  render(<ToastProvider><DeviceSignIn linkedCode="12<b>34</b>5678" /></ToastProvider>)
  expect(screen.getByLabelText('Code')).toHaveValue('123456')
})

test('shows the device, then approves it', async () => {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) =>
    init?.method === 'POST' ? json(200, { ...waiting, state: 'approved' }) : json(200, waiting))
  vi.stubGlobal('fetch', fetchMock)
  view()
  typeCode('123456')
  fireEvent.click(screen.getByRole('button', { name: 'Continue' }))
  expect(await screen.findByText(/wants to sign in as you/)).toHaveTextContent('Infuse 8.1 on Living room TV wants to sign in as you.')
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/me/device-sign-in/123456', expect.anything())
  fireEvent.click(screen.getByRole('button', { name: 'Approve' }))
  expect(await screen.findByText('Living room TV can now sign in as you.')).toBeInTheDocument()
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/me/device-sign-in/123456/approve', expect.objectContaining({ method: 'POST' }))
  expect(screen.getByLabelText('Code')).toHaveValue('')
})

test('denies the device', async () => {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => (init?.method === 'POST' ? json(204) : json(200, waiting)))
  vi.stubGlobal('fetch', fetchMock)
  view()
  typeCode('123456')
  fireEvent.click(screen.getByRole('button', { name: 'Continue' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Deny' }))
  expect(await screen.findByText('Living room TV cannot sign in with this code.')).toBeInTheDocument()
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/me/device-sign-in/123456/deny', expect.objectContaining({ method: 'POST' }))
})

test('Back returns to the code field and sends nothing', async () => {
  const fetchMock = vi.fn(async () => json(200, waiting))
  vi.stubGlobal('fetch', fetchMock)
  view()
  typeCode('123456')
  fireEvent.click(screen.getByRole('button', { name: 'Continue' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Back' }))
  expect(screen.getByLabelText('Code')).toHaveValue('')
  expect(fetchMock).toHaveBeenCalledTimes(1)
})

test('says when no device waits with the code', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => refused(404, 'device_sign_in_not_found')))
  view()
  typeCode('654321')
  fireEvent.click(screen.getByRole('button', { name: 'Continue' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('No device waits with this code.')
  expect(screen.getByLabelText('Code')).toHaveAttribute('aria-invalid', 'true')
})

test('says how long to wait after too many wrong codes', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => refused(429, 'too_many_attempts', { 'Retry-After': '120' })))
  view()
  typeCode('654321')
  fireEvent.click(screen.getByRole('button', { name: 'Continue' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Too many attempts. Try again in 2 minutes.')
})

test('a code approved meanwhile goes back to the field with the reason', async () => {
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: RequestInit) =>
    init?.method === 'POST' ? refused(409, 'device_sign_in_approved') : json(200, waiting)))
  view()
  typeCode('123456')
  fireEvent.click(screen.getByRole('button', { name: 'Continue' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Approve' }))
  await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent('This code is approved already.'))
  expect(screen.getByLabelText('Code')).toBeInTheDocument()
})
