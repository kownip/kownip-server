import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { loadConfig, ToastProvider } from '@kow/shared'
import { ApiPanel } from './SettingsDeveloper'

afterEach(async () => {
  cleanup()
  vi.unstubAllGlobals()
  vi.stubGlobal('fetch', vi.fn(async () => new Response(null, { status: 404 })))
  await loadConfig()
  vi.unstubAllGlobals()
})

async function setApiBase(apiBase: string) {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ apiBase }))))
  await loadConfig()
  vi.unstubAllGlobals()
  vi.stubGlobal('fetch', vi.fn(async () => new Response(null, { status: 404 })))
}

function renderPage() {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <ToastProvider>
        <MemoryRouter><ApiPanel /></MemoryRouter>
      </ToastProvider>
    </QueryClientProvider>,
  )
}

test('the spec links point at the same origin without an apiBase', async () => {
  await setApiBase('')
  renderPage()
  expect(screen.getByRole('link', { name: 'YAML' })).toHaveAttribute('href', '/openapi.yaml')
  expect(screen.getByRole('link', { name: 'JSON' })).toHaveAttribute('href', '/openapi.json')
})

test('the spec links use the configured apiBase', async () => {
  await setApiBase('https://moss.example.test:8080')
  renderPage()
  expect(screen.getByRole('link', { name: 'YAML' })).toHaveAttribute('href', 'https://moss.example.test:8080/openapi.yaml')
  expect(screen.getByRole('link', { name: 'JSON' })).toHaveAttribute('href', 'https://moss.example.test:8080/openapi.json')
})

test('Copy link copies the absolute URL and says so', async () => {
  await setApiBase('')
  const writeText = vi.fn(async () => {})
  vi.stubGlobal('navigator', { clipboard: { writeText } })
  vi.stubGlobal('isSecureContext', true)
  renderPage()
  fireEvent.click(screen.getByRole('button', { name: 'Copy Link' }))
  await waitFor(() => expect(writeText).toHaveBeenCalledWith(`${window.location.origin}/openapi.yaml`))
  expect(await screen.findByText('Link copied')).toBeInTheDocument()
})

test('Copy link copies the apiBase URL, and reports a failed copy', async () => {
  await setApiBase('https://moss.example.test:8080')
  const writeText = vi.fn(async () => { throw new Error('denied') })
  vi.stubGlobal('navigator', { clipboard: { writeText } })
  vi.stubGlobal('isSecureContext', true)
  renderPage()
  fireEvent.click(screen.getByRole('button', { name: 'Copy Link' }))
  await waitFor(() => expect(writeText).toHaveBeenCalledWith('https://moss.example.test:8080/openapi.yaml'))
  expect(await screen.findByText("Can't copy on this page.")).toBeInTheDocument()
})
