import { expect, test } from './fixtures'
import { servers } from './support/env'
import { appUrl, CLOCK_SETTLE_MS, createRoom, joinFromPill, openWidget, strip, waitForPlayer, type Peer } from './support/watchParty'
import { diffMs, readPair, readPosition } from './support/measure'
import { expectInSync, measureFrom } from './support/sync'

/** The id of the title in the host's room. */
const roomItem = async (host: Peer): Promise<string | undefined> => {
  const res = await host.context.request.get(`${servers().appUrl}/api/v1/watch-party/rooms/current`)
  return ((await res.json()) as { item: { id: string } | null }).item?.id
}

/** The room's first title plays by itself once both are ready. */
const bothPlay = async (host: Peer, guest: Peer) => {
  for (const { page } of [host, guest]) {
    await expect.poll(async () => (await readPosition(page))?.paused, { message: 'the first title plays by itself' }).toBe(false)
  }
}

// A room starts on the Watch Party page with no title. The host chooses the title on a title page, then changes it mid-play.
test('a room without a title: the host chooses one, it plays when both are ready, then the host changes it, and both players follow', async ({ peer, movie, otherMovie }, info) => {
  const host = await peer()
  const guest = await peer()

  // The host starts a room: no title, so no player.
  const { code } = await createRoom(host)
  await expect(host.page.getByText('Play any title to watch it here.')).toBeVisible()
  await expect(host.page.getByRole('button', { name: 'Open Player' })).toHaveCount(0)
  await expect(host.page.locator('video')).toHaveCount(0)

  // The guest joins by code and waits: no player either.
  await guest.page.goto(appUrl(`/watch-party/${code}`))
  await guest.page.getByRole('button', { name: 'Join Room' }).click()
  await expect.poll(() => guest.page.getByRole('button', { name: /2 members/ }).count()).toBeGreaterThan(0)
  await expect(guest.page.locator('video')).toHaveCount(0)

  // The host opens the movie's title page and chooses it: the host's player opens, and the guest, who has no player
  // open, gets Join in the header pill and joins.
  await host.page.goto(appUrl(`/title/${movie.id}`))
  await expect(host.page.getByRole('button', { name: /^Watch Party, 2 members/ }).first()).toBeVisible()
  const chosenAt = Date.now()
  await host.page.getByRole('button', { name: /^Play/ }).first().click()
  await waitForPlayer(host.page)
  await joinFromPill(guest)
  await expect.poll(() => strip(host.page)).toHaveLength(2)

  // The first title of a room waits until everybody is ready, then plays by itself: both stay in sync.
  await bothPlay(host, guest)
  await host.page.waitForTimeout(CLOCK_SETTLE_MS)
  const result = await measureFrom(chosenAt, host, guest, info)
  await expectInSync(host, guest, result)

  const firstLength = (await readPosition(host.page))!.duration

  // The host changes the title while it plays: both players move to the second one.
  // The page's own Play: the corner player, outside `main`, has one too.
  await host.page.goto(appUrl(`/title/${otherMovie.id}`))
  await host.page.getByRole('main').getByRole('button', { name: /^Play/ }).first().click()
  // The room watches something else, so Play asks first.
  const changedAt = Date.now()
  await host.page.getByRole('alertdialog', { name: otherMovie.title }).getByRole('button', { name: 'Play Now' }).click()
  await expect.poll(() => roomItem(host), { message: "the room's title changes" }).toBe(otherMovie.id)
  for (const page of [host.page, guest.page]) {
    // The host's player is in the corner on the title page and swaps its stream; the guest's page is the player page.
    await expect.poll(async () => (await readPosition(page))?.duration ?? firstLength, { timeout: 30_000, message: 'the player moved to the second title' }).not.toBe(firstLength)
    await waitForPlayer(page)
  }
  await host.page.waitForTimeout(CLOCK_SETTLE_MS)
  // The room played, so it plays the second title by itself. The host measures from the corner player, on the title page.
  const second = await measureFrom(changedAt, host, guest, info)
  await expectInSync(host, guest, second)
})

// Play from a title page: the host's Play goes to the room, a member's Play on another title asks the host.
test('in a room without a title, the host plays from a title page; a guest asks the host for another title', async ({ peer, movie, otherMovie }) => {
  const host = await peer()
  const guest = await peer()

  const { code } = await createRoom(host)
  await expect(host.page.getByText('Play any title to watch it here.')).toBeVisible()
  await guest.page.goto(appUrl(`/watch-party/${code}`))
  await guest.page.getByRole('button', { name: 'Join Room' }).click()
  await expect.poll(() => guest.page.getByRole('button', { name: /2 members/ }).count()).toBeGreaterThan(0)

  // The host's primary Play on a title page sets the room's title; the host's player opens, the guest joins from the pill.
  await host.page.goto(appUrl(`/title/${movie.id}`))
  await host.page.getByRole('button', { name: /^Play/ }).first().click()
  await waitForPlayer(host.page)
  await joinFromPill(guest)
  expect(await roomItem(host)).toBe(movie.id)
  await bothPlay(host, guest)
  const roomLength = (await readPosition(host.page))!.duration

  // The guest opens another title and presses Play: no player opens for it, the guest can ask the host.
  await guest.page.goto(appUrl(`/title/${otherMovie.id}`))
  await expect(guest.page.getByRole('button', { name: /^Watch Party, 2 members/ }).first()).toBeVisible()
  await guest.page.getByRole('main').getByRole('button', { name: /^Play/ }).first().click()
  await guest.page.getByRole('alertdialog', { name: otherMovie.title }).getByRole('button', { name: 'Ask the Host' }).click()
  await expect(guest.page.getByText('Sent to the host')).toBeVisible()

  // The room did not move: same title, and both players play on where the room is.
  expect(await roomItem(host)).toBe(movie.id)
  await bothPlay(host, guest)
  const [a, b] = await readPair(host.page, guest.page)
  for (const now of [a, b]) expect(now!.duration).toBe(roomLength)
  expect(diffMs(a, b), 'ms apart; the app counts up to 500 as in the room (READY_TOL)').toBeLessThanOrEqual(500)
  // The host finds the request in the room's panel.
  await openWidget(host.page)
  await expect(host.page.getByRole('region', { name: 'Queue' }).getByText(otherMovie.title)).toBeVisible()
})
