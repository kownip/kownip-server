import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { adminPath } from '../router'
import { RenameDialog } from './RenameDialog'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
const counts = (c: Partial<Record<string, number>>) => ({ move: 0, unchanged: 0, collision: 0, too_long: 0, missing_metadata: 0, unsafe: 0, ...c })

const PLAN = {
  plan_id: 'plan-1', library_id: 'lib-1', folders: false,
  counts: counts({ move: 1, collision: 1 }),
  items: [
    { file_id: 'f2', from: 'Ronin.1998.720p.BluRay.mkv', to: 'Ronin (1998) Bluray-720p.mkv', status: 'collision', extras: [] },
    { file_id: 'f1', from: 'Heat (1995)/Heat.1995.1080p.BluRay.x264-GRP.mkv', to: 'Heat (1995)/Heat (1995) Bluray-1080p.mkv', status: 'move', extras: [{ from: 'Heat (1995)/Heat.1995.1080p.BluRay.x264-GRP.en.srt', to: 'Heat (1995)/Heat (1995) Bluray-1080p.en.srt' }] },
  ],
}

/** The preview and apply routes. `applyWith` answers the apply. */
function stub(applyWith: () => Response) {
  const calls: { path: string; body: Record<string, unknown> }[] = []
  let previews = 0
  const fetcher = vi.fn(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]!
    const body = init?.body ? JSON.parse(String(init.body)) : {}
    calls.push({ path, body })
    if (path === '/api/v1/admin/libraries/lib-1/rename-preview') {
      previews += 1
      return json(200, { ...PLAN, plan_id: `plan-${previews}`, folders: Boolean(body.folders) })
    }
    if (path === '/api/v1/admin/libraries/lib-1/rename') return applyWith()
    return json(404, {})
  })
  vi.stubGlobal('fetch', fetcher)
  return calls
}

function renderDialog() {
  const onDone = vi.fn()
  const onClose = vi.fn()
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[adminPath('/libraries')]}>
        <RenameDialog library={{ id: 'lib-1', name: 'Movies' }} onClose={onClose} onDone={onDone} />
      </MemoryRouter>
    </QueryClientProvider>,
  )
  return { onDone, onClose }
}

test('the folders choice makes the preview again with folders', async () => {
  const calls = stub(() => json(200, {}))
  renderDialog()
  await screen.findByText('1 file to rename, 1 kept (1 name taken)')
  fireEvent.click(screen.getByLabelText('Also Move Each File Into the Folders the Naming Settings Make'))
  await waitFor(() => expect(calls.at(-1)).toEqual({ path: '/api/v1/admin/libraries/lib-1/rename-preview', body: { folders: true } }))
})

test('a file that changed or failed stays on screen with the reason', async () => {
  stub(() => json(200, {
    moved: 0, changed: 0, failed: 1,
    results: [{ file_id: 'f1', from: 'Heat (1995)/Heat.1995.1080p.BluRay.x264-GRP.mkv', to: 'x', result: 'failed', error: 'the new path is taken' }],
  }))
  const { onDone } = renderDialog()
  fireEvent.click(await screen.findByRole('button', { name: 'Rename 1 file' }))
  expect(await screen.findByText('the new path is taken')).toBeInTheDocument()
  expect(screen.getByText(/1 file could not be renamed/)).toBeInTheDocument()
  expect(onDone).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Done' }))
  expect(onDone).toHaveBeenCalledWith('Renamed 0 files in Movies.')
})

test('an old plan is made again and the reason shows', async () => {
  const calls = stub(() => json(404, { error: { code: 'not_found', message: 'no such plan' } }))
  renderDialog()
  fireEvent.click(await screen.findByRole('button', { name: 'Rename 1 file' }))
  expect(await screen.findByText(/The preview was out of date/)).toBeInTheDocument()
  await waitFor(() => expect(calls.filter((c) => c.path.endsWith('rename-preview')).length).toBe(2))
  expect(await screen.findByRole('button', { name: 'Rename 1 file' })).toBeEnabled()
})
