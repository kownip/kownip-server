import { expect, test } from './fixtures'
import { CLOCK_SETTLE_MS, appUrl, joinFromPill, roomOfTwo, strip } from './support/watchParty'
import { expectInSync, playAndMeasure } from './support/sync'

// A member's page enters the room by itself after a reload: no Resume step. It connects as not watching, and the
// room's title asks through the join notice instead of opening a player.
test('after a reload the guest is back in the room by itself, idle, and Join in the pill brings them into sync', async ({ peer, movie }, info) => {
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)

  // The guest goes to Home and reloads there (a reload on the player page reopens that page's player, as the guest's own).
  await guest.page.goto(appUrl('/'))
  await guest.page.reload()
  await expect(guest.page.getByRole('button', { name: /^Watch Party, 2 members/ }).first()).toBeVisible()
  await expect(guest.page.getByRole('button', { name: 'Resume', exact: true })).toHaveCount(0)
  await expect(guest.page.locator('.pl')).toHaveCount(0) // no player opened by itself
  await expect.poll(() => strip(host.page), { message: 'the host sees the guest as idle' }).toEqual([expect.any(String), expect.stringMatching(/, Idle$/)])

  await joinFromPill(guest)
  await expect.poll(() => strip(host.page), { message: 'the guest watches again' }).toHaveLength(2)
  await expect.poll(async () => (await strip(host.page)).some((n) => n.endsWith(', Idle'))).toBe(false)
  await host.page.waitForTimeout(CLOCK_SETTLE_MS)
  const result = await playAndMeasure(host, guest, info)
  await expectInSync(host, guest, result)
})
