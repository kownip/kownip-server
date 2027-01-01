import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import type { User } from '../../api/queries/users'
import { PreferencesTab } from './PreferencesTab'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const user = { id: 'u1', username: 'ada', display_name: 'Ada', is_admin: false } as User

function renderTab(prefs: () => Response) {
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    const u = new URL(String(url), 'http://moss')
    if (u.pathname === '/api/v1/admin/users/u1/preferences') return prefs()
    if (u.pathname === '/api/v1/libraries') return json({ items: [{ id: 'l1', name: 'Films', kind: 'movies', storage_type: 'local', root_path: '/m', scan_interval_s: 0, created_at: '2026-01-01T00:00:00Z' }] })
    return json({ error: { code: 'not_found', message: 'x' } }, 404)
  }))
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter><PreferencesTab user={user} /></MemoryRouter>
    </QueryClientProvider>,
  )
}

test('one card for each area with only what was saved, and nothing to change', async () => {
  renderTab(() => json({
    title_count: 2,
    items: [
      { key: 'playback', value: { version: 1, seek_seconds: 10, quality: 'original', autoplay_next_episode: true }, updated_at: '2026-12-01T10:00:00Z' },
      { key: 'browse', value: { version: 1, pinnedLibraries: ['l1'] }, updated_at: '2026-12-02T10:00:00Z' },
    ],
  }))
  const playback = await screen.findByRole('region', { name: 'Playback' })
  expect(playback).toHaveTextContent('Seek Interval')
  expect(playback).toHaveTextContent('10 seconds')
  expect(playback).toHaveTextContent('Preferred Quality')
  expect(playback).toHaveTextContent('Play Next Episode Automatically')
  expect(playback).not.toHaveTextContent('Remember Volume')
  expect(playback).toHaveTextContent(/Last changed Dec 1, 2026/)
  expect(within(screen.getByRole('region', { name: 'Browsing and Controls' })).getByText('Films')).toBeInTheDocument()
  expect(screen.getByRole('region', { name: 'Subtitles and Languages' })).toHaveTextContent('2 titles have their own audio or subtitle choice.')
  expect(screen.queryByRole('region', { name: 'Appearance' })).not.toBeInTheDocument()
  expect(screen.getByText(/You cannot change it here/)).toBeInTheDocument()
  expect(screen.queryByRole('button')).not.toBeInTheDocument()
  expect(screen.queryByRole('textbox')).not.toBeInTheDocument()
  expect(screen.queryByRole('checkbox')).not.toBeInTheDocument()
})

test('nothing saved says the user has the defaults', async () => {
  renderTab(() => json({ items: [], title_count: 0 }))
  expect(await screen.findByText('Ada has not saved a preference and uses the defaults.')).toBeInTheDocument()
})

test('an error offers Retry', async () => {
  renderTab(() => json({ error: { code: 'internal', message: 'disk gone' } }, 500))
  const alert = await screen.findByRole('alert')
  expect(alert).toHaveTextContent('Could not load the preferences')
  expect(within(alert).getByRole('button', { name: 'Retry' })).toBeInTheDocument()
})
