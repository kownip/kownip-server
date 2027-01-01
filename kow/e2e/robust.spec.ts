import { expect, test } from './fixtures'
import { diffMs, readPair } from './support/measure'
import { press, reveal, roomOfTwo, seekTo, startRoom } from './support/watchParty'

test('sign-out ends the room on this tab: another user who signs in sees no room and no socket', async ({ peer, admin, movie }) => {
  const host = await peer()
  const [other] = await admin.createUsers(1, 'u')
  const sockets: Array<{ closed: boolean }> = []
  host.page.on('websocket', (ws) => {
    if (!ws.url().includes('/watch-party/rooms/')) return
    const s = { closed: false }
    sockets.push(s)
    ws.on('close', () => { s.closed = true })
  })
  await startRoom(host, movie)
  expect(sockets.some((s) => !s.closed), 'the room socket is open').toBe(true)

  await host.page.evaluate("location.hash = '#/'") // a route change, not a reload: the page keeps its state
  await reveal(host.page)
  await host.page.getByRole('button', { name: 'Account menu' }).click()
  await host.page.getByRole('menuitem', { name: 'Sign out' }).click()
  await host.page.getByRole('alertdialog', { name: 'Sign out?' }).getByRole('button', { name: 'Sign out' }).click()
  await host.page.getByLabel('Username').fill(other!.username)
  await host.page.getByLabel('Password').fill(other!.password)
  await host.page.getByRole('button', { name: 'Sign in', exact: true }).click()
  await expect(host.page.getByRole('button', { name: 'Account menu' })).toBeVisible()

  await expect(host.page.locator('video')).toHaveCount(0)
  expect(sockets.every((s) => s.closed), 'no room socket stays open').toBe(true)
  await host.page.getByRole('button', { name: /^Watch Party/ }).first().click()
  // The header menu of a person in no room: the way to the Watch Party page, not to a room.
  await expect(host.page.getByRole('button', { name: 'Open Watch Party' })).toBeVisible()
  await expect(host.page.getByRole('button', { name: 'Open room' })).toHaveCount(0)
})

test('seeks: the host seeks 10 times in 30 s and the guest gets no drift prompt', async ({ peer, movie }) => {
  test.setTimeout(120_000)
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  await press(host.page, 'Play')
  await host.page.waitForTimeout(4000)
  const prompt = guest.page.getByText(/ (ahead of|behind) the room/)
  for (let i = 0; i < 10; i++) {
    await seekTo(host.page, 0.1 + 0.07 * i)
    await host.page.waitForTimeout(2600)
    await expect(prompt, `no drift prompt after seek ${i + 1}`).toHaveCount(0)
  }
  await host.page.waitForTimeout(4000)
  await expect(prompt).toHaveCount(0)
})

test('Sync: a guest pushed 4 s off that presses Sync is within 100 ms of the host within 5 s', async ({ peer, movie }) => {
  test.setTimeout(120_000)
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  await press(host.page, 'Play')
  await host.page.waitForTimeout(5000)
  await guest.page.evaluate(`(() => { const v = document.querySelector('video'); v.currentTime = v.currentTime + 4 })()`)
  const sync = guest.page.getByRole('button', { name: /^Sync now/ })
  await sync.waitFor({ timeout: 15_000 })
  const pressedAt = Date.now()
  await sync.click()
  await expect.poll(async () => {
    const [a, b] = await readPair(host.page, guest.page)
    return !!a && !!b && !a.paused && !b.paused ? diffMs(a, b) : null
  }, { timeout: 5000, intervals: [250], message: 'the guest is back within 100 ms of the host' }).toBeLessThanOrEqual(100)
  expect(Date.now() - pressedAt).toBeLessThanOrEqual(5500)
})
