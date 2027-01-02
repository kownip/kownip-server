// The page of the episode of a Continue watching card takes every swipe to the right: while it comes in, while the episode list still loads, and
// while the list takes the episode over under the finger. A page that was swiped away does not come back, and a swipe down closes the title.
// Run: node <skill>/bin/verify-kownip.mjs drive episode-drawer-swipe
export default async function episodeDrawerSwipe({ open, api, app, expect, step, evidence }) {
  const admin = await api('admin')
  const { items: [series] } = await admin.get('/api/v1/search?q=Apothecary&kind=series')
  const { items: episodes } = await admin.get(`/api/v1/series/${series.id}/episodes`)
  const going = episodes.find((e) => e.season_number === 1 && e.number === 2)
  await admin.put(`/api/v1/items/${going.id}/progress`, { position_ms: 60_000, duration_ms: 1_400_000, watched: false })
  const failed = []
  /** One case: a press on the card, the list's answer after `answer` ms, then a swipe. */
  const run = async (name, answer, act) => {
    const page = await open('admin', { phone: true })
    page.setDefaultTimeout(6000)
    const invite = page.locator('.wp-mob-notice')
    await page.addLocatorHandler(invite, () => invite.getByRole('button').filter({ hasNotText: 'Join' }).first().click())
    const touch = await page.context().newCDPSession(page)
    await page.route(`**/api/v1/series/${series.id}/episodes*`, async (route) => { await new Promise((r) => setTimeout(r, answer)); await route.continue().catch(() => undefined) })
    const send = (type, x, y = 620) => touch.send('Input.dispatchTouchEvent', { type, touchPoints: x === undefined ? [] : [{ x, y }] })
    /** A finger down, `hold` ms still after `still` px, then on to `far` px to the right, or down. */
    const swipe = async ({ from = 20, still = 0, hold = 0, far = 340, down = false } = {}) => {
      const at = (d) => (down ? [195, 300 + d] : [from + d])
      await send('touchStart', ...at(0))
      let held = false
      for (let d = 0; d <= far; d += 20) {
        if (!held && d >= still) { held = true; await page.waitForTimeout(hold) }
        await send('touchMove', ...at(d))
        await page.waitForTimeout(12)
      }
      await send('touchEnd')
    }
    await page.goto(app('/'))
    const shelf = page.locator('.hm-shelf').filter({ has: page.getByRole('heading', { name: 'Continue Watching' }) })
    await expect(shelf).toBeVisible()
    await page.waitForTimeout(1000)
    const episode = page.locator('.ep')
    const title = page.locator('.td-sheet-page')
    await shelf.locator('.hm-open').first().click()
    try {
      await act({ page, swipe, episode, title, send })
      step(`${name}: ok`)
    } catch (error) {
      failed.push(name)
      step(`${name}: FAILED ${String(error.message).split('\n')[0]}`)
    }
    await evidence(page, `eds-${name}`)
    await page.close()
  }
  /** Waits until the left edge of the page passes `x` on its way in. */
  const come = (page, x) => page.waitForFunction((at) => (document.querySelector('.ep')?.getBoundingClientRect().left ?? Infinity) < at, x, { polling: 'raf' })
  /** It went, stays away past the list's answer, and the next swipe closes the title's. */
  const gone = async ({ page, swipe, episode, title }, wait) => {
    await page.waitForTimeout(wait)
    await expect(episode).toHaveCount(0)
    await expect(title).toBeVisible()
    await swipe({ down: true, far: 400 })
    await expect(title).toHaveCount(0)
  }
  await run('loaded', 0, async (at) => { await at.page.waitForTimeout(1500); await at.swipe(); await gone(at, 900) })
  await run('coming-in', 0, async (at) => { await come(at.page, 250); await at.swipe({ from: 40 }); await gone(at, 1500) })
  await run('loading', 2500, async (at) => { await at.page.waitForTimeout(900); await at.swipe(); await gone(at, 3000) })
  await run('answer-under-still-finger', 1500, async (at) => { await at.page.waitForTimeout(900); await at.swipe({ hold: 1500 }); await gone(at, 900) })
  await run('answer-during-drag', 1500, async (at) => { await at.page.waitForTimeout(900); await at.swipe({ still: 50, hold: 1500 }); await gone(at, 900) })
  await run('caught-while-coming-in', 800, async (at) => {
    // Caught just before it stands in its place and let go near it: it goes to its place, and the real episode comes into it.
    await come(at.page, 60)
    await at.send('touchStart', 20); await at.send('touchMove', 45); await at.send('touchMove', 60)
    await at.page.waitForTimeout(120)
    const caught = await at.page.evaluate(() => document.querySelector('.ep').hasAttribute('data-dragging'))
    await at.send('touchEnd')
    expect(caught).toBe(true)
    await at.page.waitForTimeout(2200)
    await expect(at.episode.getByRole('button', { name: /^(Resume|Play)/ }).first()).toBeVisible()
    await at.swipe()
    await gone(at, 900)
  })
  expect(failed).toEqual([])
}
