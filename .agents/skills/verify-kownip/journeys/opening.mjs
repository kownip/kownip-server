// Feature map: features/opening.md. The opening animation of a fresh start: once for each tab, at Home or the sign-in page, over an app
// that loads behind it. It leaves when Home has rows, after 4 s in any case, and at once at a click or a key.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive opening            (desktop)
//                             node <skill>/bin/verify-kownip.mjs drive opening --phone
const COVER = '.kownip-opening'

/** Runs in the page before the app. A browser test does not see the opening unless its tab asks for it, once: a reload finds `seen`. */
function ask() {
  if (sessionStorage.getItem('kownip.opening') === null) sessionStorage.setItem('kownip.opening', 'play')
}

/** Runs in the page before the app. It only listens: when the cover came and went, what was on the page then, and when the person pressed. */
function watch() {
  const seen = (window.__opening = { came: 0, onTop: false, left: 0, rowsAt: 0, rowsBehind: false, pressed: 0 })
  for (const type of ['click', 'keydown']) window.addEventListener(type, () => { seen.pressed ||= performance.now() }, true)
  new MutationObserver(() => {
    const cover = document.querySelector('.kownip-opening')
    const rows = document.querySelector('.hm-row .hm-open')
    if (cover && !seen.came) {
      seen.came = performance.now()
      seen.onTop = !!document.elementFromPoint(innerWidth / 2, innerHeight / 2)?.closest('.kownip-opening')
    }
    if (rows && !seen.rowsAt) { seen.rowsAt = performance.now(); seen.rowsBehind = !!cover }
    if (!cover && seen.came && !seen.left) seen.left = performance.now()
  }).observe(document, { childList: true, subtree: true })
}

export default async function opening({ open, app, expect, step, evidence, saveJson, state }) {
  if (!state.fresh) throw new Error('this journey needs `launch --fresh`')
  const times = {}
  /** A new tab at `route`. `before` sets the page up before it loads. */
  const start = async (label, { route = '/', asks = true, before } = {}) => {
    const page = await open('viewer')
    if (asks) await page.addInitScript(ask)
    await page.addInitScript(watch)
    await before?.(page)
    await page.goto(route === '/' ? app('/').replace(/#\/$/, '') : app(route), { waitUntil: 'commit' })
    const gone = async (timeout = 8000) => {
      await page.waitForFunction(() => window.__opening.left > 0, undefined, { timeout })
      const seen = await page.evaluate(() => window.__opening)
      times[label] = { ...seen, covered: Math.round(seen.left - seen.came), after: Math.round(seen.left - seen.pressed) }
      return times[label]
    }
    return { page, cover: page.locator(COVER), gone }
  }
  /** Stops its clocks, so that a busy machine does not end it before the journey presses. */
  const hold = (cover) => cover.evaluate((el) => { for (const a of el.getAnimations({ subtree: true })) a.pause() })
  const card = (page) => page.locator('.hm-row .hm-open').first()

  step('op-start: a fresh tab at Home shows the opening; Home loads behind it, and it leaves by itself')
  let { page, cover, gone } = await start('start')
  await expect(cover).toBeAttached()
  await expect(cover).toHaveAttribute('aria-hidden', 'true')
  await expect(card(page)).toBeAttached()
  await evidence(page, 'op-start')
  const whole = await gone()
  expect(whole.onTop).toBe(true)
  expect(whole.rowsBehind).toBe(true)
  // The logo leaves 2.1 s after the first picture, and the last of the cover 0.65 s later.
  expect(whole.covered).toBeGreaterThan(2600)
  expect(whole.covered).toBeLessThan(4000)
  await evidence(page, 'op-start.home')

  step('op-once: a reload of the tab has no opening, and neither has a page inside the app')
  await page.reload()
  await expect(card(page)).toBeVisible()
  expect(await page.evaluate(() => window.__opening.came)).toBe(0)
  await page.goto(app('/library'))
  await page.goto(app('/'))
  await expect(card(page)).toBeVisible()
  expect(await page.evaluate(() => window.__opening.came)).toBe(0)

  step('op-link: a tab that opens at another page has no opening, also not later at Home')
  ;({ page } = await start('link', { route: '/library' }))
  await expect(page.getByRole('main')).toBeVisible()
  await page.goto(app('/'))
  await expect(card(page)).toBeVisible()
  expect(await page.evaluate(() => window.__opening.came)).toBe(0)

  step('op-tests: a browser test that does not ask for it does not see it')
  ;({ page } = await start('unasked', { asks: false }))
  await expect(card(page)).toBeVisible()
  expect(await page.evaluate(() => window.__opening.came)).toBe(0)

  step('op-click: a click ends it at once, and the title below the pointer does not open')
  ;({ page, cover, gone } = await start('click'))
  await hold(cover)
  await expect(card(page)).toBeAttached()
  await card(page).evaluate((el) => el.scrollIntoView({ block: 'center' }))
  const box = await card(page).boundingBox()
  await page.mouse.dblclick(box.x + box.width / 2, box.y + box.height / 2)
  expect((await gone()).after).toBeLessThan(500)
  expect(new URL(page.url()).hash).toMatch(/^(#\/)?$/)
  await expect(page.locator('.drawer')).toHaveCount(0)
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2) // the control: now the same click opens it
  await expect(page).toHaveURL(/#\/title\//)

  step('op-fade: a click while it fades out by itself does not reach the page either')
  ;({ page, cover, gone } = await start('fade'))
  await expect(card(page)).toBeAttached()
  await card(page).evaluate((el) => el.scrollIntoView({ block: 'center' }))
  const under = await card(page).boundingBox()
  // The logo's own fade is the sign that it leaves. The click comes from the page: a real one could come too late.
  const hit = await cover.evaluate((el, [x, y]) => new Promise((done) => {
    const wait = () => {
      if (Number(getComputedStyle(el).opacity) === 1) return void requestAnimationFrame(wait)
      const target = document.elementFromPoint(x, y)
      done(el.isConnected && el.contains(target))
    }
    wait()
  }), [under.x + under.width / 2, under.y + under.height / 2])
  expect(hit).toBe(true)
  await gone()

  step('op-key: a key ends it at once and still does its own work: Tab moves the focus')
  ;({ page, cover, gone } = await start('key'))
  await hold(cover)
  await expect(card(page)).toBeAttached()
  await page.keyboard.press('Tab')
  expect((await gone()).after).toBeLessThan(500)
  expect(await page.evaluate(() => document.activeElement !== document.body)).toBe(true)

  step('op-slow: with a slow server the light runs down the glass again, and it is gone after 4 s in any case')
  ;({ page, cover, gone } = await start('slow', { before: (p) => p.route('**/api/v1/**', (route) => new Promise((done) => { setTimeout(done, 7000) }).then(() => route.continue().catch(() => {}))) }))
  await expect.poll(() => cover.evaluate((el) => el.getAnimations({ subtree: true }).some((a) => a.effect.getTiming().iterations === Infinity)), { timeout: 5000 }).toBe(true)
  await evidence(page, 'op-slow')
  const slow = await gone()
  expect(slow.rowsAt).toBe(0)
  expect(slow.covered).toBeGreaterThan(4000)
  expect(slow.covered).toBeLessThan(5200)

  step('op-dead: with no server the sign-in page comes, and with no app at all the page does not stay covered')
  ;({ page, gone } = await start('no-server', { before: (p) => p.route('**/api/v1/**', (route) => route.abort()) }))
  await expect(page.getByLabel('Username')).toBeAttached({ timeout: 10_000 })
  await gone()
  ;({ gone } = await start('no-app', { before: (p) => p.route('**/src/main.tsx*', (route) => route.abort()) }))
  expect((await gone()).covered).toBeLessThan(5200)

  step('op-still: with reduced motion the logo only fades: nothing moves')
  ;({ page, cover, gone } = await start('still', { before: (p) => p.emulateMedia({ reducedMotion: 'reduce' }) }))
  await expect(cover).toBeAttached()
  const moving = await cover.evaluate((el) => el.getAnimations({ subtree: true }).flatMap((a) => a.effect.getKeyframes()).filter((k) => 'transform' in k).length)
  expect(moving).toBe(0)
  await gone()

  saveJson('times', times)
}
