import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { OpenItemContext, PlayContext, type PlayFn } from '../../player/context'
import { StageContext } from '../../player/stage'
import { WatchPartyContext, type WatchParty } from '../useWatchParty'
import { makeWatchParty, makeMember, makeRoom } from '../testing'
import { Stage } from './Stage'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { 'Content-Type': 'application/json' } })

/** The room shows `item`; the player shows `open`; it knows a slot of `slot`. */
function setup() {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input).replace(/^.*\/api\/v1/, '')
    if (path === '/watch-party/rooms/current') return json({ id: 'r1', code: 'CODE99', name: 'Treble', item: { id: 'm1', title: 'Dune', kind: 'movie' } })
    return json({ items: [] })
  }))
  const play = vi.fn<PlayFn>()
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  /** `elsewhere`: the person's phone has their place. `alone`: the members are not known yet. */
  const watchParty = (item: string | null, elsewhere = false, alone = false): WatchParty => makeWatchParty({
    room: makeRoom({ name: 'Treble', host: 'u2', phase: item ? 'playing' : 'idle', item_id: item, file_id: item ? 'f1' : null }),
    memberId: 'u1:d1', userId: 'u1',
    members: alone ? [] : [makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' }), makeMember(elsewhere ? { id: 'u1:phone' } : { watching: false })],
  })
  const ui = (o: { item: string | null; open: string | null; slot: string | null; elsewhere?: boolean; alone?: boolean }) => (
    <QueryClientProvider client={client}>
      <PlayContext.Provider value={play}>
        <OpenItemContext.Provider value={o.open}>
          <StageContext.Provider value={{ register: () => {}, docked: !!o.open && o.open === o.slot, item: o.slot }}>
            <WatchPartyContext.Provider value={watchParty(o.item, o.elsewhere, o.alone)}>
              <Stage />
            </WatchPartyContext.Provider>
          </StageContext.Provider>
        </OpenItemContext.Provider>
      </PlayContext.Provider>
    </QueryClientProvider>
  )
  const view = render(ui({ item: 'm1', open: null, slot: null }))
  return { play, show: (o: Parameters<typeof ui>[0]) => view.rerender(ui(o)) }
}

test('the room title plays on the stage by itself, once the player knows the slot, with no Watch here', () => {
  const { play, show } = setup()
  // Before the slot is known, a play would open the player page: nothing plays.
  expect(play).not.toHaveBeenCalled()
  expect(screen.queryByRole('button', { name: 'Watch here' })).toBeNull()
  show({ item: 'm1', open: null, slot: 'm1' })
  expect(play).toHaveBeenCalledTimes(1)
  expect(play.mock.calls[0]![0]).toMatchObject({ id: 'm1' })
  expect(play.mock.calls[0]![0].page).toBeUndefined()
  expect(play.mock.calls[0]![0].auto).toBe(true)
  show({ item: 'm1', open: 'm1', slot: 'm1' })
  expect(play).toHaveBeenCalledTimes(1)
})

test('a title the person stopped on the page waits for Watch here; the next title the room starts plays by itself', () => {
  const { play, show } = setup()
  show({ item: 'm1', open: null, slot: 'm1' })
  show({ item: 'm1', open: 'm1', slot: 'm1' })
  show({ item: 'm1', open: null, slot: 'm1' })
  expect(play).toHaveBeenCalledTimes(1)
  expect(screen.getByRole('button', { name: 'Watch here' })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Open player' })).toBeTruthy()
  show({ item: 'm2', open: null, slot: 'm2' })
  expect(play).toHaveBeenCalledTimes(2)
  expect(play.mock.calls[1]![0]).toMatchObject({ id: 'm2' })
})

test('a title the person watches on another device waits for Watch here, also after that device stops', () => {
  const { play, show } = setup()
  show({ item: 'm1', open: null, slot: 'm1', alone: true }) // who watches is not known yet
  expect(play).not.toHaveBeenCalled()
  show({ item: 'm1', open: null, slot: 'm1', elsewhere: true })
  show({ item: 'm1', open: null, slot: 'm1' })
  expect(play).not.toHaveBeenCalled()
  screen.getByRole('button', { name: 'Watch here' }).click()
  expect(play).toHaveBeenCalledTimes(1)
  expect(play.mock.calls[0]![0].auto).toBeUndefined() // the person asked: this takes the place
})

test('a room with no title plays nothing', () => {
  const { play, show } = setup()
  show({ item: null, open: null, slot: null })
  expect(play).not.toHaveBeenCalled()
  expect(screen.getByText('No title yet')).toBeTruthy()
})
