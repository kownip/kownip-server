// The phone's bottom bar: the glass goes to a finger as it touches the bar, follows it as a lens, opens the tab under it on
// release, and rests as the tab's own glass, in the phone's bar and in the Shell's bar of a window up to 860px.
// Run: node <skill>/bin/verify-kownip.mjs drive phone-glass-bar
export default async function phoneGlassBar({ open, app, expect, step, evidence }) {
  const page = await open('admin', { phone: true })
  const invite = page.locator('.wp-mob-notice')
  await page.addLocatorHandler(invite, () => invite.getByRole('button').filter({ hasNotText: 'Join' }).first().click())
  const bar = page.locator('.side-rail:visible')
  const lens = bar.locator('.rail-lens')
  const tab = (name) => bar.locator('> .side-rail-list').getByRole('link', { name, exact: true })
  const middle = async (name) => { const b = await tab(name).boundingBox(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 } }
  const rested = async (name) => {
    await expect(tab(name)).toHaveAttribute('aria-current', 'page')
    await expect(bar).not.toHaveAttribute('data-lens', 'moving')
    await expect(lens).toBeHidden()
    expect(await bar.locator('> .side-rail-list').evaluate((el) => el.style.clipPath)).toBe('')
  }
  for (const [area, route] of [['phone', '/'], ['shell', '/preferences/appearance']]) {
    if (area === 'shell') await page.setViewportSize({ width: 820, height: 700 })
    await page.goto(app(route))
    await expect(bar).toBeVisible()
    await page.waitForTimeout(1500)
    const names = (await bar.locator('> .side-rail-list a:visible').allInnerTexts()).map((t) => t.trim())
    const [a, b, c] = area === 'phone' ? names : [names[1], names[2], names[3]]
    await tab(a).click()
    await page.waitForTimeout(800)
    await rested(a)
    step(`gb-tap-${area}: a tap sends the glass to the tab`)
    const to = await middle(b)
    const start = (await middle(a)).x
    await page.evaluate(() => {
      window.trip = []
      const end = performance.now() + 1500
      // After the frame's own callbacks, so this reads what is painted.
      const look = () => setTimeout(() => {
        const el = [...document.querySelectorAll('.side-rail')].find((r) => r.offsetWidth)?.querySelector('.rail-lens')
        const r = el?.getBoundingClientRect()
        if (r?.width) window.trip.push([Math.round(r.left + r.width / 2), Math.round(r.height)])
        if (performance.now() < end) requestAnimationFrame(look)
      })
      look()
    })
    await page.mouse.click(to.x, to.y)
    await page.waitForTimeout(1600)
    const trip = await page.evaluate(() => window.trip)
    step(`trip ${JSON.stringify(trip.filter((_, i) => i % 3 === 0))}`)
    // It sets out from the old tab, passes the middle, lifts on the way and ends on the new tab, also when the page draws the bar again.
    expect(Math.abs(trip[0][0] - start)).toBeLessThan(25)
    expect(trip.some(([x]) => Math.abs(x - (start + to.x) / 2) < Math.abs(to.x - start) / 3)).toBe(true)
    expect(Math.max(...trip.map(([, h]) => h))).toBeGreaterThan(trip.at(-1)[1] + 3)
    expect(Math.abs(trip.at(-1)[0] - to.x)).toBeLessThanOrEqual(1)
    await rested(b)
    step(`gb-drag-${area}: a drag lifts it, and release opens the tab under it`)
    const from = await middle(b)
    const end = await middle(c)
    await page.mouse.move(from.x, from.y)
    await page.mouse.down()
    await page.waitForTimeout(450)
    await evidence(page, `gb-hold-${area}`)
    await page.mouse.move((from.x + end.x) / 2, from.y, { steps: 8 })
    await page.waitForTimeout(350)
    await evidence(page, `gb-between-${area}`)
    await page.mouse.move(end.x, end.y, { steps: 8 })
    await page.waitForTimeout(350)
    await evidence(page, `gb-over-${area}`)
    await page.mouse.up()
    await rested(c)
    await page.waitForTimeout(400)
    await evidence(page, `gb-rest-${area}`)
    step(`gb-touch-${area}: a finger on another tab calls the glass before it lets go, and the glass stays with it`)
    const centre = () => lens.evaluate((el) => { const r = el.getBoundingClientRect(); return r.left + r.width / 2 })
    await page.mouse.move(from.x, from.y)
    await page.mouse.down()
    await page.waitForTimeout(450)
    expect(Math.abs((await centre()) - from.x)).toBeLessThan(2)
    await expect(tab(c)).toHaveAttribute('aria-current', 'page') // nothing opened yet
    const lags = []
    for (let i = 1; i <= 20; i++) {
      const x = from.x + ((end.x - from.x) * i) / 20
      await page.mouse.move(x, from.y)
      await page.waitForTimeout(16)
      lags.push(Math.round(Math.abs((await centre()) - x)))
    }
    step(`behind the finger by (px) ${JSON.stringify(lags)}`)
    expect(Math.max(...lags)).toBeLessThan(25)
    await page.mouse.up()
    await rested(c)
    step(`gb-back-${area}: hold and release on the same tab stays`)
    const url = page.url()
    await page.mouse.down(); await page.waitForTimeout(300); await page.mouse.up()
    await rested(c)
    expect(page.url()).toBe(url)
    await tab(a).click()
    await rested(a)
  }
}
