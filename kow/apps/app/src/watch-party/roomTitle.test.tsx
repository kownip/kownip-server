import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { PlayContext, type PlayFn } from '../player/context'
import { WATCH_PARTY_KEYS } from '../queries/watchParty'
import { WatchPartyBridge } from './WatchPartyBridge'
import { useRoomTitle } from './roomTitle'
import { makeMember, makeRoom, makeWatchParty } from './testing'
import { WatchPartyContext } from './useWatchParty'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const Name = () => <p>{useRoomTitle().ref?.title ?? 'no name'}</p>

test('a new title is read once for everyone who shows it, and the player opens with its name', async () => {
  const answers: (() => void)[] = []
  vi.stubGlobal('fetch', vi.fn((input: Request | string) => String(typeof input === 'string' ? input : input.url).includes('/rooms/current')
    ? new Promise<Response>((done) => answers.push(() => done(new Response(JSON.stringify({ id: 'r1', item: { id: 'm1', title: 'Dune', kind: 'movie' } }), { headers: { 'content-type': 'application/json' } }))))
    : Promise.resolve(new Response('{}', { status: 500, headers: { 'content-type': 'application/json' } }))))
  const play = vi.fn<PlayFn>()
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  client.setQueryData(WATCH_PARTY_KEYS.current, { id: 'r1' } as never)
  const tree = (item: string | null) => (
    <QueryClientProvider client={client}>
      <PlayContext.Provider value={play}>
        <WatchPartyContext.Provider value={makeWatchParty({ room: makeRoom({ item_id: item, phase: item ? 'paused' : 'idle', changed_by: 'u1', changed_by_device: 'u1:d1' }), members: [makeMember()], memberId: 'u1:d1' })}>
          <WatchPartyBridge><Name /><Name /></WatchPartyBridge>
        </WatchPartyContext.Provider>
      </PlayContext.Provider>
    </QueryClientProvider>
  )
  const { rerender } = render(tree(null))
  rerender(tree('m1'))
  await act(async () => {})
  expect(answers).toHaveLength(1)
  await act(async () => { answers.forEach((a) => a()) })
  await vi.waitFor(() => expect(play).toHaveBeenCalled())
  expect(play.mock.lastCall![0]).toMatchObject({ id: 'm1', title: 'Dune' })
  expect(screen.getAllByText('Dune')).toHaveLength(2)
})
