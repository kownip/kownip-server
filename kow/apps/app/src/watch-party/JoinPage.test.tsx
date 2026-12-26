import { act, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes } from 'react-router'
import { ApiError } from '@kow/shared'
import { expect, it, vi } from 'vitest'
import { previewWatchPartyRoom } from '../queries/watchParty'
import { JoinPage } from './JoinPage'

vi.mock('../search/SearchPages', () => ({ Frame: ({ children }: { children: React.ReactNode }) => <main>{children}</main> }))
vi.mock('../queries/watchParty', async (real) => ({ ...await real<typeof import('../queries/watchParty')>(), previewWatchPartyRoom: vi.fn() }))

it('shows no room and no Join to a person the host removed, also when the page saw the room before', async () => {
  const preview = vi.mocked(previewWatchPartyRoom)
  preview.mockResolvedValueOnce({ id: 'r1', name: 'Olive Cove', item: null, host: { name: 'Admin' }, member_count: 1 } as never)
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={['/watch-party/ABC']}><Routes><Route path="/watch-party/:code" element={<JoinPage />} /></Routes></MemoryRouter>
    </QueryClientProvider>,
  )
  expect(await screen.findByRole('button', { name: 'Join room' })).toBeInTheDocument()
  preview.mockRejectedValue(new ApiError(403, 'removed', 'removed'))
  await act(() => client.refetchQueries())
  expect(await screen.findByText('The host removed you from this room. Ask the host to invite you again.')).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Join room' })).toBeNull()
  expect(screen.queryByText('Olive Cove')).toBeNull()
})
