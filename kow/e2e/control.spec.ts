import { expect, test } from './fixtures'
import { diffMs, readPair, readPosition } from './support/measure'
import { closeRoom, openRoomSettings, openWidget, press, reveal, roomOfTwo, seekTo, setControl } from './support/watchParty'

const MID = '.pl-mid button'

test('host-only: the setting reaches the room, the guest is locked out, the host still drives', async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  await press(host.page, 'Play')
  await host.page.waitForTimeout(4000)

  await setControl(host.page, 'Host only')
  // The host's own settings show it, and the room told the guest.
  await openRoomSettings(host.page)
  await host.page.getByRole('button', { name: 'Playback', exact: true }).click()
  await expect(host.page.getByRole('button', { name: 'Who Controls Playback: Host only' })).toBeVisible()
  await closeRoom(host.page)

  await reveal(guest.page)
  const buttons = guest.page.locator(MID)
  await expect(buttons).toHaveCount(3)
  for (const b of await buttons.all()) await expect(b).toBeDisabled()
  await expect(guest.page.getByRole('slider', { name: 'Seek' })).toHaveAttribute('aria-disabled', 'true')

  // Space and a click on the seek bar do nothing in the room.
  const before = await readPair(host.page, guest.page)
  await guest.page.keyboard.press('Space')
  await guest.page.waitForTimeout(1500)
  await seekTo(guest.page, 0.8)
  await guest.page.waitForTimeout(1500)
  const after = await readPair(host.page, guest.page)
  expect(after[0]!.paused).toBe(before[0]!.paused)
  expect(after[1]!.paused).toBe(before[1]!.paused)
  expect(Math.abs(after[0]!.pos - before[0]!.pos), 'host moved only by playing').toBeLessThan(5000)
  expect(Math.abs(after[1]!.pos - before[1]!.pos), 'guest moved only by playing').toBeLessThan(5000)

  // The host still drives: Pause reaches the guest.
  await press(host.page, 'Pause')
  await expect.poll(async () => (await readPosition(guest.page))?.paused, { timeout: 5000 }).toBe(true)
})

test('everyone: the guest can pause the room after the host hands controls back', async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  await press(host.page, 'Play')
  await host.page.waitForTimeout(4000)
  await setControl(host.page, 'Host only')
  await expect.poll(async () => { await reveal(guest.page); return guest.page.locator(MID).first().isDisabled() }).toBe(true)
  await setControl(host.page, 'Everyone')
  await expect.poll(async () => { await reveal(guest.page); return guest.page.locator(MID).first().isDisabled() }).toBe(false)

  await press(guest.page, 'Pause')
  await expect.poll(async () => (await readPosition(host.page))?.paused, { timeout: 5000 }).toBe(true)
  await host.page.waitForTimeout(1000)
  const [a, b] = await readPair(host.page, guest.page)
  expect(diffMs(a, b)).toBeLessThanOrEqual(150)
})

test('room settings apply: a new name reaches the guest', async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  await openRoomSettings(host.page)
  await host.page.getByRole('button', { name: 'Room', exact: true }).click()
  const name = host.page.getByRole('textbox', { name: 'Name' })
  await name.fill('Friday night')
  await name.press('Enter')
  await closeRoom(host.page)

  await openWidget(guest.page)
  await expect(guest.page.getByRole('region', { name: 'Friday night' })).toBeVisible() // the panel is named after the room
})
