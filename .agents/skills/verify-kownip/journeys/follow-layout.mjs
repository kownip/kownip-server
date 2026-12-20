// What follows the layout by its events and not by a timer: the Libraries split fills the window also after its header grows, and
// a setting's spotlight stays on its target while the page settles, scrolls the page for room, and leaves the page to the person.
// Run: node <skill>/bin/verify-kownip.mjs drive follow-layout
export default async function followLayout({ open, app, expect, step, evidence }) {
  for (const phone of [false, true]) await check(await open('admin', { phone }), phone, { app, expect, step, evidence })
}

async function check(page, phone, { app, expect, step, evidence }) {
  const size = phone ? 'phone' : 'desktop'
  if (!phone) {
    step('fl-split: the split ends at the bottom of the canvas, also after the header grows')
    await page.goto(app('/library'))
    const split = page.locator('.lb-split')
    await expect(split).toBeVisible()
    const spare = () => split.evaluate((el) => {
      const canvas = el.closest('.canvas')
      return Math.round(canvas.getBoundingClientRect().top + canvas.clientHeight - parseFloat(getComputedStyle(canvas).paddingBottom) - el.getBoundingClientRect().bottom)
    })
    await expect.poll(spare).toBeLessThanOrEqual(1)
    expect(await spare()).toBeGreaterThanOrEqual(-1)
    const before = (await split.boundingBox()).height
    await page.locator('.lb-lead').evaluate((el) => { el.style.height = '90px' })
    await expect.poll(async () => before - (await split.boundingBox()).height).toBeGreaterThan(40)
    expect(Math.abs(await spare())).toBeLessThanOrEqual(1)
    await evidence(page, 'fl-split')
  }
  for (const [name, path] of [['public-url', '/admin/networking?setting=admin.settings.server.public_url'], ['link-ttl', '/admin/settings?setting=admin.settings.playback.link_ttl']]) {
    step(`fl-spot-${name}-${size}: the spotlight is on its target and the card is clear of it`)
    await page.goto(app(path))
    const spot = page.locator('.spot')
    await expect(spot).toBeVisible()
    const miss = () => page.evaluate(() => {
      const target = document.querySelector('[data-spot-target]').getBoundingClientRect()
      const style = document.querySelector('.spot').style
      return Math.round(Math.abs(target.top + target.height / 2 - parseFloat(style.getPropertyValue('--y'))))
    })
    await page.waitForTimeout(900)
    expect(await miss()).toBeLessThanOrEqual(1)
    const gap = await page.evaluate(() => {
      const target = document.querySelector('[data-spot-target]').getBoundingClientRect()
      const card = document.querySelector('.spot-card').getBoundingClientRect()
      return { over: card.top < target.bottom && card.bottom > target.top, inside: card.top >= 0 && card.bottom <= innerHeight }
    })
    expect(gap).toEqual({ over: false, inside: true })
    await evidence(page, `fl-spot-${name}-${size}`)
    await page.mouse.wheel(0, 60)
    await page.waitForTimeout(300)
    expect(await miss()).toBeLessThanOrEqual(1)
    await page.keyboard.press('Escape')
    await expect(spot).toBeHidden()
  }
}
