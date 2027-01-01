// No sideways scrolling at 390 px wide, on the pages a Watch Party room touches.
import { expect, test } from './fixtures'
import { appUrl, joinByCode, startRoom } from './support/watchParty'
import type { Page } from '@playwright/test'

const overflow = (page: Page) => page.evaluate(() => {
  const root = document.documentElement
  return { scroll: root.scrollWidth, client: root.clientWidth, body: document.body.scrollWidth }
})

async function expectNoSideways(page: Page, where: string) {
  await page.waitForTimeout(800)
  const o = await overflow(page)
  expect(o.client, `${where}: viewport width`).toBe(390)
  expect(o.scroll, `${where}: page is wider than the screen`).toBeLessThanOrEqual(o.client)
  expect(o.body, `${where}: body is wider than the screen`).toBeLessThanOrEqual(o.client)
}

test('390 px: home, title, join and player pages do not overflow', async ({ peer, movie }) => {
  const host = await peer()
  const phone = await peer({ phone: true })
  await phone.page.goto(appUrl('/'))
  await expectNoSideways(phone.page, 'home')
  await phone.page.goto(appUrl(`/title/${movie.id}`))
  await expect(phone.page.getByRole('button', { name: /^(Play|Resume)/ }).first()).toBeVisible()
  await expectNoSideways(phone.page, 'title')

  const room = await startRoom(host, movie)
  await phone.page.goto(appUrl(`/watch-party/${room.code}`))
  await expect(phone.page.getByRole('button', { name: 'Join Room' })).toBeVisible()
  await expectNoSideways(phone.page, 'join')

  await joinByCode(phone, room.code)
  await phone.page.waitForTimeout(1500)
  await expectNoSideways(phone.page, 'player')
  // The phone also shows the room at home (resume card and widget).
  await phone.page.goto(appUrl('/'))
  await expectNoSideways(phone.page, 'home in a room')
})
