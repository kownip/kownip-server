import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes } from 'react-router'
import { AuthProvider, TABLET_QUERY, ToastProvider, applyLook } from '@kow/shared'
import { PreferencesPage } from './PreferencesPage'
import { acquisitionClient } from '../testAcquisition'

beforeEach(() => {
  localStorage.clear()
  applyLook()
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const renderAt = (path: string) => render(
  <QueryClientProvider client={acquisitionClient({ defaultOptions: { queries: { retry: false } } })}>
    <AuthProvider>
      <MemoryRouter initialEntries={[path]}>
        <Routes><Route path="/preferences/:section" element={<ToastProvider><PreferencesPage /></ToastProvider>} /></Routes>
      </MemoryRouter>
    </AuthProvider>
  </QueryClientProvider>,
)

test('Effects: reduce transparency and reduce motion apply and are kept in this browser; planned effects are disabled', () => {
  renderAt('/preferences/appearance?tab=effects')
  const group = screen.getByRole('radiogroup', { name: 'Reduce Transparency' })
  fireEvent.click(within(group).getByRole('radio', { name: 'On' }))
  expect(document.documentElement.getAttribute('data-reduce-transparency')).toBe('on')
  const motion = screen.getByRole('radiogroup', { name: 'Reduce Motion' })
  expect(within(motion).getByRole('radio', { name: 'Follow System' })).toBeChecked()
  fireEvent.click(within(motion).getByRole('radio', { name: 'On' }))
  expect(document.documentElement).toHaveAttribute('data-reduced-motion')
  expect(localStorage.getItem('kow-look')).toBe('{"theme":"glass","reduceTransparency":"on","reduceMotion":"on","blur":"medium"}')
  fireEvent.click(within(motion).getByRole('radio', { name: 'Off' }))
  expect(document.documentElement).not.toHaveAttribute('data-reduced-motion')
  expect(screen.getAllByText('Coming Soon').length).toBeGreaterThan(0)
})

test('Effects: blur strength applies at once, and Reduce transparency turns it off and says why', () => {
  renderAt('/preferences/appearance?tab=effects')
  const low = within(screen.getByRole('radiogroup', { name: 'Blur Strength' })).getByRole('radio', { name: 'Low' })
  fireEvent.click(low)
  expect(low).toBeChecked()
  expect(document.documentElement).toHaveAttribute('data-blur', 'low')
  const reason = 'Reduce Transparency is on, so there is no blur.'
  expect(screen.queryByText(reason)).toBeNull()
  fireEvent.click(within(screen.getByRole('radiogroup', { name: 'Reduce Transparency' })).getByRole('radio', { name: 'On' }))
  expect(low).toBeDisabled()
  expect(screen.getByText(reason)).toBeInTheDocument()
})

test('subtitle design edits are a draft until Save writes them', () => {
  renderAt('/preferences/player')
  fireEvent.click(screen.getByRole('tab', { name: 'Subtitles' }))
  fireEvent.click(screen.getByRole('button', { name: 'Preview & Edit' }))
  const save = screen.getByRole('button', { name: 'Save' })
  expect(save).toBeDisabled()
  fireEvent.click(screen.getByRole('button', { name: /^Style:/ }))
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Fansub' }))
  expect(localStorage.getItem('kow-subtitle-style')).toBeNull()
  expect(save).toBeEnabled()
  fireEvent.click(save)
  expect(JSON.parse(localStorage.getItem('kow-subtitle-style')!).preset).toBe('fansub')
  expect(screen.getByRole('status')).toHaveTextContent('Subtitle style saved')
  expect(screen.getByRole('button', { name: 'Saved' })).toBeDisabled()
})


test('a link from search opens the tab and points a Spotlight at the named row', async () => {
  Element.prototype.scrollIntoView = vi.fn()
  renderAt('/preferences/player?tab=audio&setting=audio-lang')
  const spot = await screen.findByRole('dialog', { name: 'Setting: Preferred Language' })
  expect(spot.textContent).toContain('audio language to prefer')
  expect(document.querySelector('[data-setting="audio-lang"][data-spot-target]')).toBeTruthy()
  expect(spot.querySelector('.spot-ring')).toBeNull()
})

test('General: each side has a preview that names what its swipes do, follows the choices and can be paused', async () => {
  renderAt('/preferences/general')
  const group = (title: string) => screen.getByRole('heading', { level: 3, name: title }).closest('div')!
  const says = (title: string) => within(group(title)).getAllByRole('definition').map((d) => d.textContent)
  expect(says('Swipe Right')).toEqual(['Resume', 'From Start'])
  // Search is only for administrators, and nobody is signed in here.
  expect(says('Swipe Left')).toEqual(['Set Watched', 'Nothing (administrators only)'])
  fireEvent.click(screen.getByRole('button', { name: 'Long Swipe Right: Play From Beginning' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Nothing' }))
  await waitFor(() => expect(says('Swipe Right')).toEqual(['Resume', 'Resume, as the short swipe']))
  const toggle = within(group('Swipe Right')).getByRole('button', { name: /the swipe right preview/ })
  const before = toggle.getAttribute('aria-label')
  fireEvent.click(toggle)
  expect(toggle.getAttribute('aria-label')).not.toBe(before)
})

test('Watch Party is its own page: General has no switch for it, /preferences/watch-party does', async () => {
  const { unmount } = renderAt('/preferences/general')
  expect(await screen.findByRole('heading', { name: 'Swipe Actions' })).toBeInTheDocument()
  expect(screen.queryByRole('switch', { name: 'Watch Party' })).toBeNull()
  unmount()
  renderAt('/preferences/watch-party')
  expect(await screen.findByRole('switch', { name: 'Watch Party' })).toBeInTheDocument()
})

test('Calendar: the switch, and while it is on the view, the week start and the specials', () => {
  renderAt('/preferences/calendar')
  fireEvent.click(within(screen.getByRole('radiogroup', { name: 'Calendar View' })).getByRole('radio', { name: 'List' }))
  fireEvent.click(within(screen.getByRole('radiogroup', { name: 'Week Starts on' })).getByRole('radio', { name: 'Monday' }))
  fireEvent.click(screen.getByRole('switch', { name: 'Show Specials' }))
  expect(['view', 'weekStart', 'specials'].map((k) => localStorage.getItem(`kow.calendar.${k}`))).toEqual(['"list"', '"monday"', 'true'])
  fireEvent.click(screen.getByRole('switch', { name: 'Show Calendar' }))
  expect(localStorage.getItem('kow.calendar.enabled')).toBe('false')
  expect(screen.queryByRole('radiogroup')).toBeNull()
  expect(screen.queryByRole('switch', { name: 'Show Specials' })).toBeNull()
})

test('Calendar on a phone has no view to choose', () => {
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  renderAt('/preferences/calendar')
  expect(screen.getByRole('radiogroup', { name: 'Week Starts on' })).toBeInTheDocument()
  expect(screen.queryByRole('radiogroup', { name: 'Calendar View' })).toBeNull()
})

test('settings that kownip will not have on the web are gone, and the Audio tab keeps the rest', () => {
  const { unmount } = renderAt('/preferences/appearance?tab=effects')
  expect(screen.queryByText('Edge sheen')).toBeNull()
  unmount()
  renderAt('/preferences/player?tab=audio')
  expect([...document.querySelectorAll('[data-setting]')].map((row) => row.getAttribute('data-setting'))).toEqual(['audio-lang', 'remember-volume'])
})

test('Player Video shows Controls as a section of its own, without the removed settings', () => {
  renderAt('/preferences/player')
  const controls = screen.getByRole('heading', { level: 2, name: 'Controls' }).closest('section')!
  expect(within(controls).getByText('Hide Controls After')).toBeInTheDocument()
  for (const gone of ['Picture fit', 'Resume where you left off', 'Button style', 'Control size']) {
    expect(screen.queryByText(gone)).not.toBeInTheDocument()
  }
})

test('Player Video settings work: each saves its field of the playback document and keeps the others', async () => {
  let stored: Record<string, unknown> = { version: 1, seek_seconds: 15 }
  const puts: Record<string, unknown>[] = []
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    if (url === '/api/v1/me/preferences/playback') {
      if (init?.method === 'PUT') {
        stored = (JSON.parse(String(init.body)) as { value: Record<string, unknown> }).value
        puts.push(stored)
      }
      return new Response(JSON.stringify({ value: stored, updated_at: '2026-01-01T00:00:00Z' }), { status: 200 })
    }
    return new Response(JSON.stringify({ error: { code: 'not_found', message: 'not found' } }), { status: 404 })
  }))
  renderAt('/preferences/player')
  const quality = screen.getByRole('radiogroup', { name: 'Preferred Quality' })
  await waitFor(() => expect(within(quality).getByRole('radio', { name: 'Automatic' })).toBeChecked())
  expect(within(quality).getByRole('radio', { name: 'Original' })).toBeEnabled()
  fireEvent.click(within(quality).getByRole('radio', { name: '720p' }))
  await waitFor(() => expect(stored).toEqual({ version: 1, seek_seconds: 15, quality: '720p' }))

  const hide = screen.getByRole('radiogroup', { name: 'Hide Controls After' })
  await waitFor(() => expect(within(hide).getByRole('radio', { name: '3 s' })).toBeChecked())
  await waitFor(() => expect(within(hide).getByRole('radio', { name: 'Never' })).toBeEnabled())
  fireEvent.click(within(hide).getByRole('radio', { name: 'Never' }))
  await waitFor(() => expect(stored).toMatchObject({ hide_controls_seconds: 0 }))

  for (const [name, field] of [['Play Next Episode', 'autoplay_next_episode'], ['Skip Intro Button', 'skip_buttons']] as const) {
    const sw = screen.getByRole('switch', { name })
    await waitFor(() => expect(sw).toBeEnabled())
    expect(sw).toBeChecked()
    fireEvent.click(sw)
    await waitFor(() => expect(stored).toMatchObject({ [field]: false }))
  }
  cleanup()
  renderAt('/preferences/player?tab=audio')
  const remember = screen.getByRole('switch', { name: 'Remember Volume' })
  await waitFor(() => expect(remember).toBeEnabled())
  fireEvent.click(remember)
  await waitFor(() => expect(stored).toMatchObject({ remember_volume: false }))
  expect(stored).toEqual({ version: 1, seek_seconds: 15, quality: '720p', hide_controls_seconds: 0, autoplay_next_episode: false, skip_buttons: false, remember_volume: false })
  expect(puts).toHaveLength(5)
})

test('Seek Interval: defaults to 10 s, loads stored seek_seconds, and saves PUT on change', async () => {
  let stored: Record<string, unknown> | undefined
  const puts: unknown[] = []
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? 'GET'
    if (url === '/api/v1/me/preferences/playback') {
      if (method === 'PUT') {
        const body = JSON.parse(String(init?.body)) as { value: Record<string, unknown> }
        puts.push(body)
        stored = body.value
        return new Response(JSON.stringify({ value: stored, updated_at: '2026-01-01T00:00:00Z' }), { status: 200 })
      }
      if (!stored) return new Response(JSON.stringify({ error: { code: 'no_preference', message: 'not found' } }), { status: 404 })
      return new Response(JSON.stringify({ value: stored, updated_at: '2026-01-01T00:00:00Z' }), { status: 200 })
    }
    return new Response(JSON.stringify({ error: { code: 'not_found', message: 'not found' } }), { status: 404 })
  }))

  const first = renderAt('/preferences/player')
  const group = screen.getByRole('radiogroup', { name: 'Seek Interval' })
  await waitFor(() => expect(within(group).getByRole('radio', { name: '10 s' })).toBeEnabled())
  expect(within(group).getByRole('radio', { name: '10 s' })).toBeChecked()

  fireEvent.click(within(group).getByRole('radio', { name: '15 s' }))
  await waitFor(() => expect(puts).toEqual([{ value: { version: 1, seek_seconds: 15 } }]))
  await waitFor(() => expect(within(group).getByRole('radio', { name: '15 s' })).toBeChecked())

  first.unmount()
  stored = { version: 1, seek_seconds: 30 }
  renderAt('/preferences/player')
  const reloaded = screen.getByRole('radiogroup', { name: 'Seek Interval' })
  await waitFor(() => expect(within(reloaded).getByRole('radio', { name: '30 s' })).toBeChecked())
})

test('search link for seek_seconds spotlights Seek interval on Player Video', async () => {
  Element.prototype.scrollIntoView = vi.fn()
  renderAt('/preferences/player?tab=video&setting=seek-seconds')
  const spot = await screen.findByRole('dialog', { name: 'Setting: Seek Interval' })
  expect(spot.textContent).toContain('skip buttons and double-tap jump')
  expect(document.querySelector('[data-setting="seek-seconds"][data-spot-target]')).toBeTruthy()
})

const layoutIs = (tablet: boolean) => vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes(tablet ? TABLET_QUERY : 'max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))

test('Layout has the bottom bar in the phone layout only, and its width on a touch tablet only', () => {
  const wide = renderAt('/preferences/layout')
  expect(screen.queryByRole('tab', { name: 'Bottom Bar' })).toBeNull()
  wide.unmount()
  layoutIs(false)
  const phone = renderAt('/preferences/layout?tab=bottom-bar')
  expect(screen.getByRole('list', { name: 'Pages of the Bottom Bar' })).toBeInTheDocument()
  expect(screen.queryByRole('radiogroup', { name: 'Bottom Bar' })).toBeNull()
  phone.unmount()
  layoutIs(true)
  renderAt('/preferences/layout?tab=bottom-bar')
  fireEvent.click(within(screen.getByRole('radiogroup', { name: 'Bottom Bar' })).getByRole('radio', { name: 'Full Width' }))
  expect(localStorage.getItem('kow.bottomBar')).toBe('"full"')
})

test('the bottom bar: ticking and moving pages changes the picture; a full bar takes no more, the last page stays, and Reset undoes it', () => {
  layoutIs(false)
  renderAt('/preferences/layout?tab=bottom-bar')
  const box = (name: string) => screen.getByRole('checkbox', { name: `${name} in the bottom bar` })
  const picture = () => screen.getByRole('figure').querySelector('figcaption')!.textContent
  expect(screen.queryByRole('button', { name: 'Reset' })).toBeNull()
  expect(box('Watch Party')).toBeDisabled()
  fireEvent.click(box('Calendar'))
  fireEvent.click(box('Watch Party'))
  expect(picture()).toBe('The bottom bar with Home, Library, Search, Watch Party, More.')
  fireEvent.keyDown(screen.getByRole('button', { name: 'Move Search' }), { key: 'ArrowUp' })
  expect(picture()).toBe('The bottom bar with Home, Search, Library, Watch Party, More.')
  fireEvent.click(box('Library'))
  fireEvent.click(box('Watch Party'))
  expect(box('Search')).toBeDisabled()
  fireEvent.click(screen.getByRole('button', { name: 'Reset' }))
  expect(picture()).toBe('The bottom bar with Home, Library, Search, Calendar, More.')
})
