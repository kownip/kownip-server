import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { AboutPage } from './AboutPage'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('About has the versions, the licences with those of the data in use, and the project', async () => {
  vi.stubGlobal('fetch', vi.fn(async (url: string) => new Response(JSON.stringify(url.includes('/me') ? { id: 'u1', username: 'bo', display_name: 'Bo', is_admin: false } : { name: 'Den', version: '1.4.0', spec_version: '0.90.0', signin: { methods: ['password'] }, attributions: ['Intro data from IntroDB.'] }), { status: 200 })))
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider><MemoryRouter><AboutPage /></MemoryRouter></AuthProvider>
    </QueryClientProvider>,
  )
  expect(screen.getByRole('heading', { name: 'About' })).toBeInTheDocument()
  const versions = screen.getByRole('region', { name: 'Versions' })
  await screen.findByText('1.4.0')
  expect(versions).toHaveTextContent('Server Name' + 'Den' + 'Server' + '1.4.0' + 'Server API' + '0.90.0' + 'Web App' + __APP_VERSION__)
  expect(screen.getByRole('region', { name: 'Licences' })).toHaveTextContent('Intro data from IntroDB.')
  expect(screen.getByRole('link', { name: 'kownip on GitHub' })).toHaveAttribute('href', 'https://github.com/kownip/kownip-server')
})
