import { expect, test } from './fixtures'
import { diffMs, readPair, readPosition } from './support/measure'
import { press, pressAt, roomOfTwo, seekTo } from './support/watchParty'
import { expectInSync, noteRelands, playAndMeasure } from './support/sync'

test('play: host and guest stay in sync (median over 20 s: 200 ms)', async ({ peer, movie }, info) => {
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  const result = await playAndMeasure(host, guest, info)
  await expectInSync(host, guest, result)
  await noteRelands(host, guest, result, info)
})

test('pause: the guest pauses at once, on the same frame', async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  await press(host.page, 'Play')
  await host.page.waitForTimeout(5000)
  await guest.page.evaluate(`(() => { window.__pausedAt = null; document.querySelector('video').addEventListener('pause', () => { window.__pausedAt = Date.now() }, { once: true }) })()`)
  const clickedAt = await pressAt(host.page, 'Pause')
  await expect.poll(() => guest.page.evaluate<number | null>('window.__pausedAt'), { timeout: 3000 }).not.toBeNull()
  const latency = (await guest.page.evaluate<number>('window.__pausedAt')) - clickedAt
  expect(latency, 'ms from the host click to the guest pausing').toBeLessThanOrEqual(500)
  await host.page.waitForTimeout(1500)
  const [a, b] = await readPair(host.page, guest.page)
  expect(a?.paused).toBe(true)
  expect(b?.paused).toBe(true)
  expect(diffMs(a, b)).toBeLessThanOrEqual(150)
})

test('seek: the guest follows the host and both play on in sync', async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  await press(host.page, 'Play')
  await host.page.waitForTimeout(5000)
  const length = (await readPosition(host.page))!.duration
  const target = length * 0.2
  await seekTo(host.page, 0.2)
  await host.page.waitForTimeout(9000)
  const diffsAfter: number[] = []
  for (let i = 0; i < 6; i++) {
    const [a, b] = await readPair(host.page, guest.page)
    const d = diffMs(a, b)
    if (d !== null && !a!.paused && !b!.paused) diffsAfter.push(d)
    await host.page.waitForTimeout(500)
  }
  const [a, b] = await readPair(host.page, guest.page)
  expect(diffsAfter.length, 'both playing after the seek').toBeGreaterThan(0)
  expect(Math.max(...diffsAfter)).toBeLessThanOrEqual(150)
  expect(Math.abs(a!.pos / 1000 - target)).toBeLessThan(20)
  expect(Math.abs(b!.pos / 1000 - target)).toBeLessThan(20)
})
