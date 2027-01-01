import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { Link, MemoryRouter } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { KeyboardTip } from './KeyboardTip'
import { useHideHelpButton } from './helpButton'

afterEach(() => {
  cleanup()
  localStorage.clear()
  vi.unstubAllGlobals()
})

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 })

/** The help on a signed-in page, with the viewer's appearance document on a stand-in moss (`stored` is what it holds;
    null is nothing saved yet). The puts it receives are collected. */
function help(stored: object | null, at = '/', isAdmin = false, page: React.ReactNode = null) {
  const puts: unknown[] = []
  let held = stored
  vi.stubGlobal('fetch', vi.fn(async (url: RequestInfo | URL, init?: RequestInit) => {
    if (String(url).includes('/me/preferences/appearance')) {
      if (init?.method === 'PUT') { const body = JSON.parse(String(init.body)); puts.push(body); held = body.value; return json({}) }
      return held ? json({ key: 'appearance', value: held }) : new Response(JSON.stringify({ error: { code: 'no_preference', message: 'none' } }), { status: 404 })
    }
    return json({ id: 'u2', username: 'bo', display_name: 'Bo', is_admin: isAdmin })
  }))
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={[at]}>
          <input aria-label="elsewhere" />
          <Link to="/title/t1">Open Title</Link>
          <Link to="/">Go home</Link>
          {page}
          <KeyboardTip />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
  return puts
}

test('the tip links to General preferences and is shown once per browser', async () => {
  help(null)
  await screen.findByRole('button', { name: 'Keyboard Shortcuts' })
  act(() => { document.dispatchEvent(new CustomEvent('kow:poster-hint', { detail: true })) })
  expect(screen.getByRole('status')).toHaveTextContent('Space opens the title · Enter plays')
  expect(screen.getByRole('link', { name: /Keyboard tip/ })).toHaveAttribute('href', '/preferences/general')
  expect(localStorage.getItem('kow.keyboardTip.seen.u2.poster')).toBe('1')
  cleanup()
  help(null)
  await screen.findByRole('button', { name: 'Keyboard Shortcuts' })
  act(() => { document.dispatchEvent(new CustomEvent('kow:poster-hint', { detail: true })) })
  expect(screen.queryByRole('status')).toBeNull()
})

test('the switch in the preview hides the button and saves the choice on moss beside what else the document holds', async () => {
  const puts = help({ version: 1, scheme: 'ocean' })
  fireEvent.click(await screen.findByRole('button', { name: 'Keyboard Shortcuts' }))
  fireEvent.click(await screen.findByRole('switch', { name: 'Show ? button' }))
  await waitFor(() => expect(puts).toEqual([{ value: { version: 1, scheme: 'ocean', keyboardHelpButton: false } }]))
  fireEvent.keyDown(document.body, { key: 'Escape' })
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Keyboard Shortcuts' })).toBeNull())
})


test('the spotlight previews a tip even when the help button and tips are disabled', async () => {
  help({ version: 1, keyboardHelpButton: false, keyboardTipsDisabled: true })
  await waitFor(() => {
    fireEvent.keyDown(document.body, { key: '?' })
    expect(screen.getByRole('dialog', { name: 'Keyboard Shortcuts' })).toBeInTheDocument()
  })
  fireEvent.keyDown(document.body, { key: '?' })
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Keyboard Shortcuts' })).toBeNull())
  act(() => { document.dispatchEvent(new Event('kow:preview-keyboard-tip')) })
  const spotlight = screen.getByRole('dialog', { name: 'Keyboard Tip Preview' })
  expect(spotlight).toHaveTextContent('Space opens the title')
  expect(spotlight.querySelector('.spot-ring')).toBeNull()
  expect(spotlight.querySelector('.spot-card')).toHaveAttribute('data-static')
  expect(spotlight.querySelector('.kb-poster-hint .kb-poster-hint-content')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Keyboard Shortcuts' })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Got It' }))
  expect(screen.queryByRole('dialog', { name: 'Keyboard Tip Preview' })).toBeNull()
  expect(screen.queryByRole('button', { name: 'Keyboard Shortcuts' })).toBeNull()
  expect(localStorage.getItem('kow.keyboardTip.seen.u2.poster')).toBeNull()
})

function FullWindowPage() { useHideHelpButton(); return null }

test('a page that hides the button (the Watch Party page) has no ? button while it is on screen, and the ? key still opens the help', async () => {
  help(null, '/watch-party', false, <FullWindowPage />)
  await waitFor(() => {
    fireEvent.keyDown(document.body, { key: '?' })
    expect(screen.getByRole('dialog', { name: 'Keyboard Shortcuts' })).toBeInTheDocument()
  })
  expect(screen.queryByRole('button', { name: 'Keyboard Shortcuts' })).toBeNull()
  cleanup()
  help(null, '/watch-party')
  expect(await screen.findByRole('button', { name: 'Keyboard Shortcuts' })).toBeInTheDocument()
})
