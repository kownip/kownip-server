import { expect, test } from './fixtures'
import { appUrl, joinByCode, joinFromList, startRoom, strip } from './support/watchParty'
import { readPosition } from './support/measure'

test('start a room and join by code: the player opens for both', async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  const room = await startRoom(host, movie)
  expect(room.code).toBeTruthy()

  await joinByCode(guest, room.code)
  // The guest's page left the join page and the player shows the room's title.
  expect(await readPosition(guest.page)).not.toBeNull()
  await expect(guest.page.locator('video')).toHaveCount(1)
  await expect.poll(() => strip(guest.page)).toHaveLength(2)
  await expect.poll(() => strip(host.page)).toHaveLength(2)
})

test('join from the room list on the Watch Party page', async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  const room = await startRoom(host, movie)
  await joinFromList(guest, host)
  await expect.poll(() => strip(host.page)).toHaveLength(2)
  const mine = await guest.context.request.get(`${new URL(guest.page.url()).origin}/api/v1/watch-party/rooms/current`)
  expect(((await mine.json()) as { id: string }).id).toBe(room.id)
})

test('a wrong code says so and does not open the player', async ({ peer }) => {
  const guest = await peer()
  await guest.page.goto(appUrl('/watch-party/nosuchroom'))
  await expect(guest.page.getByRole('alert')).toBeVisible()
  await expect(guest.page.locator('video')).toHaveCount(0)
})
