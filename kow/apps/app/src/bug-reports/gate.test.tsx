// The whole app as a release is built: without the bug reports. gate.testers.test.tsx has the build for testers.
// A build decides when its modules load, so each has a file of its own and loads the app with plain imports. Loading takes
// seconds on a busy machine: inside a test it would count to the test's time limit.
import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { loadAdmin } from '../adminChunk'
import { App } from '../App'
import { navGroups } from '../systemNav'
import { BugButton } from './load'
import { bugServer } from './testServer'

await loadAdmin()

afterEach(() => { cleanup(); vi.unstubAllGlobals(); window.location.hash = '' })

test('a release has no bug button, page or menu entry', async () => {
  window.location.hash = '#/admin/bug-reports'
  bugServer()
  render(<App />)
  expect(await screen.findByText('Not found')).toBeInTheDocument()
  expect(navGroups(true).flat().map((item) => item.to)).not.toContain('/bug-reports')
  expect(BugButton).toBeNull()
  expect(screen.queryByRole('button', { name: /Report a bug/ })).toBeNull()
})
