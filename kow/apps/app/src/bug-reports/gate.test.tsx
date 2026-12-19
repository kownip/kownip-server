import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { bugServer } from './testServer'

beforeEach(() => { vi.resetModules(); window.location.hash = '#/admin/bug-reports' })
afterEach(() => { cleanup(); vi.unstubAllGlobals(); window.location.hash = '' })

/** The whole app, as a build with or without the bug reports. */
async function build(on: boolean) {
  vi.stubGlobal('__BUG_REPORTS__', on)
  bugServer()
  const [{ App }, { navGroups }, { BugButton }] = await Promise.all([import('../App'), import('../systemNav'), import('./load')])
  render(<App />)
  return { pages: navGroups(true).flat().map((item) => item.to), BugButton }
}

test('a release has no bug button, page or menu entry', async () => {
  const { pages, BugButton } = await build(false)
  expect(await screen.findByText('Not found', undefined, { timeout: 5000 })).toBeInTheDocument()
  expect(pages).not.toContain('/bug-reports')
  expect(BugButton).toBeNull()
  expect(screen.queryByRole('button', { name: /Report a bug/ })).toBeNull()
})

test('a build for testers has all three', async () => {
  const { pages } = await build(true)
  expect(await screen.findByRole('heading', { name: 'Bug reports' }, { timeout: 5000 })).toBeInTheDocument()
  expect(await screen.findByRole('button', { name: 'Report a bug' })).toBeInTheDocument()
  expect(pages).toContain('/bug-reports')
})
