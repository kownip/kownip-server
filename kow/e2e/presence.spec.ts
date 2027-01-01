// Presence: a device that does not show the room's player says `away`, and the room does not wait for it. A host who
// closes the player clears the title for everyone (`clear_item`). A new title reaches a guest with no player as a join
// notice: "<host> started <title>" and Join in the header pill, and a banner on a phone (which has no pill).
import type { Page } from '@playwright/test'
import { expect, servers, test } from './fixtures'
import type { Movie } from './support/api'
import { diffMs, readPair, readPosition } from './support/measure'
import { appUrl, joinFromPill, openWidget, pressAt, reveal, roomOfTwo, waitForPlayer, type Peer } from './support/watchParty'
import { maxMedianMs } from './support/sync'

/** Closes the room's player. Escape alone does not: it goes to the Watch Party page, and the stream goes on. Away from
    that page the stream is in the corner, and Close there ends it. The person is on Home after it. */
async function closePlayer(page: Page): Promise<void> {
  await reveal(page)
  await page.locator('.pl').focus()
  await page.keyboard.press('Escape')
  await expect(page).toHaveURL(/#\/watch-party$/)
  await expect(page.locator('video'), 'the stream goes on').toHaveCount(1)
  await page.goto(appUrl('/'))
  const corner = page.locator('.pl[data-mode="mini"]')
  await corner.hover()
  await corner.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(page.locator('video'), 'the player closes').toHaveCount(0)
}

/** The host, whose room has another title, plays `movie` from its title page. The page's own Play, not the Play button of
    the corner player (which is outside `main`). */
async function hostPlays(host: Peer, movie: Movie): Promise<void> {
  await host.page.goto(appUrl(`/title/${movie.id}`))
  await host.page.getByRole('main').getByRole('button', { name: /^Play/ }).first().click()
  await host.page.getByRole('alertdialog', { name: movie.title }).getByRole('button', { name: 'Play Now' }).click()
  await expect.poll(async () => {
    const res = await host.context.request.get(`${servers().appUrl}/api/v1/watch-party/rooms/current`)
    return ((await res.json()) as { item?: { id: string } }).item?.id
  }, { message: "the room's title changes" }).toBe(movie.id)
}

/** The room in the header of a page without the full player. */
const pill = (guest: Peer) => guest.page.locator('.wp-pill')

test('the host closes the player: the guest player closes and the Watch Party page says who stopped the video', async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  await closePlayer(host.page)
  await expect(guest.page.locator('video'), "the guest's player closes").toHaveCount(0, { timeout: 10_000 })
  await guest.page.goto(appUrl('/watch-party'))
  await expect(guest.page.getByText(`${host.user.username} stopped the video`)).toBeVisible()
  await expect(guest.page.getByText('No title yet')).toBeVisible()
  await host.page.goto(appUrl('/watch-party'))
  await expect(host.page.getByText('Play any title to watch it here.')).toBeVisible()
})

test('the host plays another title: the guest on Home gets the notice, joins, and is in sync within 5 s', async ({ peer, movie, otherMovie }) => {
  test.setTimeout(150_000)
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  await closePlayer(guest.page) // the guest leaves the player: away
  await hostPlays(host, otherMovie)
  await waitForPlayer(host.page)
  await expect(pill(guest)).toContainText(`${host.user.username} started ${otherMovie.title}`)
  await expect(guest.page.locator('video'), 'no player opens by itself').toHaveCount(0)

  const joinedAt = Date.now()
  await joinFromPill(guest)
  await host.page.goto(appUrl(`/watch/${otherMovie.id}`)) // the host's player is in the corner on the title page
  await pressAt(host.page, 'Play')
  await expect.poll(async () => {
    const [a, b] = await readPair(host.page, guest.page)
    return !!a && !!b && !a.paused && !b.paused ? diffMs(a, b) : null
  }, { timeout: 5000, intervals: [100], message: 'the guest is within 100 ms of the host' }).toBeLessThanOrEqual(100)
  console.log(`  in sync ${Date.now() - joinedAt} ms after Join`)
  expect(Date.now() - joinedAt).toBeLessThanOrEqual(5500)

  // It stays there: the median over 10 s is within the sync limit.
  const d: number[] = []
  for (let i = 0; i < 20; i++) {
    const v = diffMs(...(await readPair(host.page, guest.page)))
    if (v !== null) d.push(v)
    await host.page.waitForTimeout(500)
  }
  d.sort((x, y) => x - y)
  const median = d[Math.floor(d.length / 2)]!
  console.log(`  after Join: median ${median.toFixed(1)} ms, n=${d.length}`)
  expect(median, 'median |host - guest| in ms').toBeLessThanOrEqual(maxMedianMs(guest.page))
})

test('a guest who dismisses the notice never holds up the host', async ({ peer, movie, otherMovie }) => {
  const host = await peer()
  const guest = await peer({ phone: true }) // the banner with Dismiss is on a phone
  await roomOfTwo(host, guest, movie)
  await closePlayer(guest.page)
  await hostPlays(host, otherMovie)
  await waitForPlayer(host.page)
  const banner = guest.page.getByRole('status').filter({ hasText: `${host.user.username} started playing` })
  await expect(banner).toContainText(otherMovie.title)
  await banner.getByRole('button', { name: 'Dismiss' }).click()
  await expect(banner).toHaveCount(0)
  // Watch Party has no tab until the person gives it one: it is on More, whose tab says that they are in a room.
  await guest.page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'More, in a Watch Party room' }).click()
  await guest.page.getByRole('main').getByRole('button', { name: 'Watch Party', exact: true }).click()
  await expect(guest.page.getByRole('main').getByRole('button', { name: `Join ${otherMovie.title}`, exact: true }), 'the room keeps a Join button').toBeVisible()

  await host.page.goto(appUrl(`/watch/${otherMovie.id}`))
  await waitForPlayer(host.page)
  const at = await pressAt(host.page, 'Play')
  await expect.poll(async () => (await readPosition(host.page))?.paused, { timeout: 2000, intervals: [100], message: 'the host plays at once' }).toBe(false)
  console.log(`  host playing ${Date.now() - at} ms after Play`)
  // For 4 s the room never waits for the guest, and the host keeps up with the room. The driver may re-land the host
  // once to correct its start (a pause and a seek forward); that is noted, not failed on.
  const start = (await readPosition(host.page))!.pos
  const waiting = host.page.getByText(/^Waiting for/)
  for (let i = 0; i < 8; i++) {
    await expect(waiting).toHaveCount(0)
    await host.page.waitForTimeout(500)
  }
  const now = (await readPosition(host.page))!
  expect(now.pos - start, 'the host moved on with the room, ms').toBeGreaterThan(3000)
  const ev = await host.page.evaluate<Array<[number, string]>>('window.__ev')
  const relands = ev.filter((e) => e[0] > at + 1500 && e[1] === 'pause').map((e) => e[0] - at)
  if (relands.length) test.info().annotations.push({ type: 're-land', description: `host paused at ${relands.join(', ')} ms after Play` })
  await expect(guest.page.locator('video')).toHaveCount(0)
})

test('the guest closes the player, the host seeks, and the host plays again in under 1 s', async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  await pressAt(host.page, 'Play')
  await expect.poll(async () => (await readPosition(guest.page))?.paused, { timeout: 10_000 }).toBe(false)
  await host.page.waitForTimeout(2000)
  await closePlayer(guest.page)
  await host.page.waitForTimeout(1000)

  const before = (await readPosition(host.page))!
  // The click on the seek bar, timed at the click (not at the pointer moves that reveal the controls first).
  await reveal(host.page)
  const box = (await host.page.locator('.pl-track').boundingBox())!
  const seekAt = Date.now()
  await host.page.mouse.click(box.x + box.width * 0.5, box.y + box.height / 2)
  const target = before.duration * 500 // ms: half of the duration (seconds)
  let playingAt = 0
  await expect.poll(async () => {
    const r = await readPosition(host.page)
    if (r && !r.paused && Math.abs(r.pos - target) < 5000) { playingAt ||= Date.now(); return true }
    return false
  }, { timeout: 5000, intervals: [50], message: 'the host plays at the new place' }).toBe(true)
  // Playing means moving: read again and check the position went forward.
  const first = (await readPosition(host.page))!
  await host.page.waitForTimeout(500)
  const later = (await readPosition(host.page))!
  expect(later.pos - first.pos, 'the host moves after the seek, ms').toBeGreaterThan(200)
  console.log(`  host playing ${playingAt - seekAt} ms after the seek`)
  expect(playingAt - seekAt, 'ms from the seek to playing').toBeLessThan(1000)
})

test("the host's panel marks a guest whose player is closed as Idle", async ({ peer, movie }) => {
  const host = await peer()
  const guest = await peer()
  await roomOfTwo(host, guest, movie)
  await closePlayer(guest.page)
  await openWidget(host.page)
  const row = host.page.locator('.wp-member').filter({ hasText: guest.user.username })
  await expect(row).toContainText('Idle')
  await expect(row.locator('.wp-dot')).toHaveAttribute('data-dot', 'quiet')
})
