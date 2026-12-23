// Feature map: features/mini-player-scroll.md. A swipe or a wheel on the mini player scrolls the page; a drag moves the card.
// Run: node <skill>/bin/verify-kownip.mjs drive mini-player-scroll [--phone]   (after `launch --fresh`)
export default async function miniPlayerScroll({ page, app, expect, step, evidence, saveJson, phone }) {
  const player = page.getByLabel('Player', { exact: true })
  const scrollY = () => page.evaluate(() => Math.round(window.scrollY))
  const card = async () => {
    const b = await player.boundingBox()
    if (!b) throw new Error('no mini player')
    return { x: Math.round(b.x), y: Math.round(b.y), width: Math.round(b.width), height: Math.round(b.height) }
  }
  /** A point on the picture. The centre of the card is the Pause button, so take 22% from the left. */
  const grip = (b) => ({ x: Math.round(b.x + b.width * 0.22), y: Math.round(b.y + b.height / 2) })
  /** The card after its entrance animation: two equal boxes in sequence. */
  const settled = async () => {
    let last = ''
    await expect.poll(async () => { const before = last; last = JSON.stringify(await card()); return last === before }, { intervals: [200] }).toBe(true)
    return card()
  }

  step('mps-open: play the Home title, then minimise: Home has the mini player')
  await page.goto(app('/'))
  // On a new install, Home waits for the first metadata lookup of each title. moss tries it again after some minutes.
  const play = page.getByRole('button', { name: /^(Play|Resume)/ }).first()
  await expect(play).toBeVisible({ timeout: 240_000 })
  await play.click()
  await expect(page).toHaveURL(/#\/watch\//)
  await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 30_000 })
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 15_000 })
  const minimise = player.getByRole('button', { name: 'Minimise to a small window' })
  if ((await player.getAttribute('data-up')) === null) {
    if (phone) await player.locator('video').tap()
    else await player.hover()
  }
  await minimise.click()
  await expect(player).toHaveAttribute('data-mode', 'mini')
  await expect(page).toHaveURL(/#\/$/)
  // A short window, so that Home of the small library is longer than the window at each size.
  await page.setViewportSize({ width: page.viewportSize().width, height: 500 })
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollHeight - innerHeight)).toBeGreaterThan(150)
  await page.evaluate(() => window.scrollTo(0, 0))
  const start = await settled()
  await evidence(page, 'mps-open')

  if (phone) {
    const touch = await page.context().newCDPSession(page)
    const send = (type, x, y) => touch.send('Input.dispatchTouchEvent', { type, touchPoints: x === undefined ? [] : [{ x, y }] })

    step('mps-phone-scroll: a swipe up on the card scrolls the page, and the card stays')
    const from = grip(start)
    await touch.send('Input.synthesizeScrollGesture', { ...from, yDistance: -150, gestureSourceType: 'touch', speed: 2000 })
    await expect.poll(scrollY).toBeGreaterThan(100)
    const after = await settled()
    const scrolled = await scrollY()
    saveJson('mps-phone-scroll.card', { before: start, after, scrollY: scrolled })
    expect({ x: after.x, y: after.y }).toEqual({ x: start.x, y: start.y })
    await expect(page).toHaveURL(/#\/$/)
    await evidence(page, 'mps-phone-scroll')

    step('mps-phone-drag: a finger that goes sideways first, then up, moves the card and not the page')
    const at = grip(after)
    await send('touchStart', at.x, at.y)
    for (let i = 1; i <= 10; i++) { await send('touchMove', at.x - 2 * i, at.y); await page.waitForTimeout(16) }
    for (let i = 1; i <= 15; i++) { await send('touchMove', at.x - 20, at.y - 16 * i); await page.waitForTimeout(16) }
    await send('touchEnd')
    const dragged = await settled()
    saveJson('mps-phone-drag.card', { before: after, after: dragged, scrollY: await scrollY() })
    expect(dragged.y).toBeLessThan(after.y - 150)
    expect(await scrollY()).toBe(scrolled)
    await expect(page).toHaveURL(/#\/$/)
    await evidence(page, 'mps-phone-drag')

    step('mps-phone-size: the drag did not change the size, and phones of each width, held upright or turned, show the large card')
    expect(dragged.width).toBe(start.width)
    const seen = page.viewportSize()
    for (const width of [320, 390, 430]) {
      await page.setViewportSize({ width, height: 700 })
      const upright = await settled()
      expect(upright.width).toBe(Math.min(340, width - 32))
      await page.setViewportSize({ width: 700, height: width })
      const turned = await settled()
      saveJson(`mps-phone-size.${width}`, { upright, turned })
      for (const [b, w, h] of [[upright, width, 700], [turned, 700, width]]) {
        expect(b.x).toBeGreaterThanOrEqual(0)
        expect(b.y).toBeGreaterThanOrEqual(0)
        expect(b.x + b.width).toBeLessThanOrEqual(w)
        expect(b.y + b.height).toBeLessThanOrEqual(h + 1)
      }
    }
    await page.setViewportSize(seen)
    const again = await settled()
    expect(again.width).toBe(start.width)
    await evidence(page, 'mps-phone-size')

    step('mps-phone-tap: a tap on the picture opens the player')
    const tap = grip(again)
    await page.touchscreen.tap(tap.x, tap.y)
  } else {
    step('mps-desktop-wheel: the wheel over the card scrolls the page, and the card stays')
    const from = grip(start)
    await page.mouse.move(from.x, from.y)
    await page.mouse.wheel(0, 200)
    await expect.poll(scrollY).toBeGreaterThan(100)
    const after = await settled()
    const scrolled = await scrollY()
    saveJson('mps-desktop-wheel.card', { before: start, after, scrollY: scrolled })
    expect({ x: after.x, y: after.y }).toEqual({ x: start.x, y: start.y })
    await evidence(page, 'mps-desktop-wheel')

    step('mps-desktop-drag: a mouse drag straight up moves the card, and does not open the player')
    const at = grip(after)
    await page.mouse.move(at.x, at.y)
    await page.mouse.down()
    await page.mouse.move(at.x, at.y - 200, { steps: 10 })
    await page.mouse.up()
    const dragged = await settled()
    saveJson('mps-desktop-drag.card', { before: after, after: dragged, scrollY: await scrollY() })
    expect(dragged.y).toBeLessThan(after.y - 150)
    expect(await scrollY()).toBe(scrolled)
    await expect(player).toHaveAttribute('data-mode', 'mini')
    await expect(page).toHaveURL(/#\/$/)
    await evidence(page, 'mps-desktop-drag')

    step('mps-desktop-click: a click on the picture opens the player')
    const click = grip(dragged)
    await page.mouse.click(click.x, click.y)
  }
  await expect(player).toHaveAttribute('data-mode', 'full')
  await expect(page).toHaveURL(/#\/watch\//)
  await evidence(page, phone ? 'mps-phone-tap' : 'mps-desktop-click')
}
