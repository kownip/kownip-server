// The whole app as a build for testers: with the bug reports (see gate.test.tsx).
import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { loadAdmin } from '../adminChunk'
import './BugButton'
import { App } from '../App'
import { navGroups } from '../systemNav'
import { bugServer } from './testServer'

vi.hoisted(() => { vi.stubGlobal('__BUG_REPORTS__', true) }) // before the imports

await loadAdmin()

afterEach(() => { cleanup(); vi.unstubAllGlobals(); window.location.hash = '' })

test('a build for testers has the bug button, page and menu entry', async () => {
  window.location.hash = '#/admin/bug-reports'
  bugServer()
  render(<App />)
  expect(await screen.findByRole('heading', { name: 'Bug reports' })).toBeInTheDocument()
  expect(await screen.findByRole('button', { name: 'Report a bug' })).toBeInTheDocument()
  expect(navGroups(true).flat().map((item) => item.to)).toContain('/bug-reports')
})
