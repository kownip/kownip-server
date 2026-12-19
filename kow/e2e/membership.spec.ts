import { expect, test } from './fixtures'
import { readPosition } from './support/measure'
import { CLOCK_SETTLE_MS, joinByCode, openRoomSettings, press, reveal, roomOfTwo, startRoom, strip } from './support/watchParty'

test('leave and rejoin: one strip entry per user', async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  const room = await roomOfTwo(host, guest, movie)

  await openRoomSettings(guest.page)
  await guest.page.getByRole('button', { name: 'Leave Room' }).click()
  await guest.page.getByRole('alertdialog').getByRole('button', { name: 'Leave' }).click()
  await expect.poll(() => strip(host.page), { message: 'the host sees the guest leave' }).toHaveLength(1)

  await joinByCode(guest, room.code)
  await reveal(host.page)
  await expect.poll(() => strip(host.page), { message: 'the host sees the guest return' }).toHaveLength(2)
  const names = await strip(host.page)
  expect(new Set(names.map((n) => n.split(',')[0])).size, 'one entry per user').toBe(2)
  // The guest kept the title open after Leave, so the player is in the corner now: open it full.
  await guest.page.getByRole('button', { name: 'Open player' }).click()
  await expect.poll(() => strip(guest.page)).toHaveLength(2)
  await reveal(guest.page)
  await expect(guest.page.getByRole('button', { name: /^Watch Party, 2 members/ }).first()).toBeVisible()
})

test('a late joiner: the host is asked to wait or keep playing', async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  const room = await startRoom(host, movie)
  await host.page.waitForTimeout(CLOCK_SETTLE_MS) // the host's clock must settle before Play starts the room
  await press(host.page, 'Play')
  await expect.poll(async () => (await readPosition(host.page))?.paused, { timeout: 15_000, message: 'the room plays' }).toBe(false)
  await host.page.waitForTimeout(2000)

  await joinByCode(guest, room.code)
  const prompt = host.page.getByRole('alertdialog', { name: 'Someone joined' })
  await expect(prompt).toBeVisible({ timeout: 20_000 })
  await expect(prompt).toContainText(guest.user.username)
  await prompt.getByRole('button', { name: 'Keep playing' }).click()
  await expect(prompt).toBeHidden()
})
