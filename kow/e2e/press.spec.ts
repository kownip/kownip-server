// The press of everything that can be clicked (MOTION.md, "The press"), with a real mouse: what jsdom cannot show.
import { expect, test, type Locator, type Page } from '@playwright/test'
import { ADMIN } from './support/env'
import { appUrl, signIn } from './support/watchParty'

test.beforeEach(async ({ context }) => { await signIn(context, { id: '', ...ADMIN }) })

const scaleOf = (el: Locator) => el.evaluate((e) => Number(getComputedStyle(e).scale.replace('none', '1')))
const middle = async (el: Locator) => {
  const box = (await el.boundingBox())!
  return [box.x + box.width / 2, box.y + box.height / 2] as const
}
async function pressAndHold(page: Page, hit: Locator, moved = hit) {
  await page.mouse.move(...await middle(hit))
  await page.waitForTimeout(500) // the hover has settled
  const rest = await scaleOf(moved)
  await page.mouse.down()
  await expect.poll(() => scaleOf(moved)).toBeLessThan(rest - 0.005)
  await page.waitForTimeout(600)
  expect(await scaleOf(moved), 'it stays in while the button is down').toBeLessThan(rest - 0.005)
  return rest
}

test('a button goes in on the way down, stays in, and springs back on the way up', async ({ page }) => {
  await page.goto(appUrl('/preferences'))
  const button = page.locator('main button:visible, main a[href]:visible').first()
  await button.waitFor()
  const rest = await pressAndHold(page, button)
  await page.mouse.up()
  await expect.poll(() => scaleOf(button)).toBe(rest)
})

test('a click at the very edge of a button still counts', async ({ page }) => {
  await page.goto(appUrl('/preferences'))
  const button = page.locator('main button:visible, main a[href]:visible').first()
  await button.waitFor()
  await button.evaluate((el) => el.addEventListener('click', (event) => { event.preventDefault(); event.stopPropagation(); el.setAttribute('data-clicked', '') }, { capture: true }))
  const box = (await button.boundingBox())!
  await page.mouse.move(box.x + 1, box.y + box.height / 2)
  await page.mouse.down()
  await page.waitForTimeout(300)
  await page.mouse.up()
  await expect(button).toHaveAttribute('data-clicked', '')
})

test('a link that covers its card presses the card, and the click far from its words counts', async ({ page }) => {
  await page.goto(appUrl('/'))
  await page.locator('.hm-brand').first().waitFor()
  await page.evaluate(() => {
    const style = document.createElement('style')
    style.textContent = '#card { position: fixed; z-index: 9999; left: 100px; top: 100px; width: 400px; height: 200px } #cover::after { content: ""; position: absolute; inset: 0 }'
    document.head.append(style)
    document.body.insertAdjacentHTML('beforeend', '<div id="card"><button id="cover">Open</button></div>')
    document.querySelector('#cover')!.addEventListener('click', () => document.querySelector('#card')!.setAttribute('data-clicked', ''))
  })
  const card = page.locator('#card')
  await pressAndHold(page, card)
  await page.mouse.up()
  await expect(card).toHaveAttribute('data-clicked', '')
})
