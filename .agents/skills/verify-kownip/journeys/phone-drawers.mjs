// The drawers and the pages of a phone. A Continue watching card brings in the title's drawer, and then the episode's page over it from the
// right; a swipe to the right closes the page and leaves the title, and a swipe down closes that. Edit library is a drawer with folder tabs. Set Watched in the "…" changes the episode's tick. The list and the table change places.
// Sign Out asks first. A tab of the bottom bar brings its page in from its side.
// Run: node <skill>/bin/verify-kownip.mjs drive phone-drawers
export default async function phoneDrawers({ open, api, app, expect, step, evidence }) {
  // An episode to go on with, the same on every run.
  const admin = await api('admin')
  const { items: [series] } = await admin.get('/api/v1/search?q=Apothecary&kind=series')
  const { items: episodes } = await admin.get(`/api/v1/series/${series.id}/episodes`)
  const going = episodes.find((e) => e.season_number === 1 && e.number === 2)
  await admin.put(`/api/v1/items/${going.id}/progress`, { position_ms: 60_000, duration_ms: 1_400_000, watched: false })
  const page = await open('admin', { phone: true })
  page.setDefaultTimeout(6000)
  const invite = page.locator('.wp-mob-notice')
  await page.addLocatorHandler(invite, () => invite.getByRole('button').filter({ hasNotText: 'Join' }).first().click())
  const touch = await page.context().newCDPSession(page)
  /** One finger straight down the middle of the screen. */
  const swipeDown = async (from = 300) => {
    const at = (y) => [{ x: 195, y }]
    await touch.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: at(from) })
    for (let y = from; y <= from + 400; y += 25) {
      await touch.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: at(y) })
      await page.waitForTimeout(12)
    }
    await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
    await page.waitForTimeout(700)
  }
  /** One finger from the left edge to the right. */
  const swipeBack = async () => {
    const at = (x) => [{ x, y: 500 }]
    await touch.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: at(8) })
    for (let x = 8; x <= 308; x += 25) {
      await touch.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: at(x) })
      await page.waitForTimeout(12)
    }
    await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
    await page.waitForTimeout(700)
  }
  /** What `read` gives on each painted frame for `ms`, while `act` runs. */
  const film = async (read, act, ms = 700) => {
    await page.evaluate(([source, length]) => {
      const look = new Function(`return (${source})()`)
      window.film = []
      const end = performance.now() + length
      const frame = () => setTimeout(() => { window.film.push(look()); if (performance.now() < end) requestAnimationFrame(frame) })
      requestAnimationFrame(frame)
    }, [read.toString(), ms])
    await act()
    await page.waitForTimeout(ms + 100)
    return page.evaluate(() => window.film)
  }
  await page.goto(app('/'))
  const shelf = page.locator('.hm-shelf').filter({ has: page.getByRole('heading', { name: 'Continue Watching' }) })
  await expect(shelf).toBeVisible()
  await page.waitForTimeout(1500)
  const title = page.locator('.td-sheet-page')
  const episode = page.locator('.ep')
  step('pd-open: the title comes in, then the episode over it from the right')
  for (let round = 0; round < 2; round++) {
    const seen = await film(() => {
      const box = (s) => document.querySelector(s)?.getBoundingClientRect()
      return [Math.round(box('.td-sheet-page')?.top ?? -1), Math.round(box('.ep')?.left ?? -1), document.querySelectorAll('.ep').length]
    }, () => shelf.locator('.hm-open').first().click(), 1800)
    if (!round) step(JSON.stringify(seen.filter((_, i) => i % 3 === 0)))
    const lefts = seen.map(([, left]) => left).filter((left) => left >= 0)
    expect(Math.max(...lefts)).toBeGreaterThan(200) // it came from the right
    expect(lefts.every((left, i) => !i || left <= lefts[i - 1] + 1)).toBe(true) // and only went left, with no jump back when the list took it over
    expect(seen.some(([under, over]) => under >= 0 && under <= 60 && over < 0)).toBe(true) // the title was seen on its own first
    expect(Math.max(...seen.map(([, , count]) => count))).toBe(1)
    if (!round) await evidence(page, 'pd-episode')
    await swipeBack()
    await expect(episode).toHaveCount(0)
    await expect(title).toBeVisible()
    if (!round) await evidence(page, 'pd-title')
    await swipeDown()
    await expect(title).toHaveCount(0)
    if (!round) await evidence(page, 'pd-home')
  }
  step('pd-watched: Set Watched in the "…" puts the tick on the episode')
  await shelf.locator('.hm-open').first().click()
  await page.waitForTimeout(1200)
  const dots = episode.getByRole('button', { name: 'More for This Episode' }).last()
  const entry = (name) => page.getByRole('menuitem', { name, exact: true })
  /** The tick of the page's own episode in the row of the season. */
  const tick = episode.locator('.ep-card[aria-current]').getByRole('img', { name: 'Watched' })
  await expect(tick).toHaveCount(0)
  await evidence(page, 'pd-watched-off')
  await dots.click()
  await entry('Set Watched').click()
  await expect(tick).toBeVisible()
  await page.waitForTimeout(600)
  await evidence(page, 'pd-watched-on')
  await dots.click()
  await entry('Set Unwatched').click()
  await expect(tick).toHaveCount(0)
  await page.waitForTimeout(500)
  step('pd-back: Back slides it out to the right')
  const out = await film(() => { const el = document.querySelector('.ep'); return el ? Math.round(el.getBoundingClientRect().left) : null }, () => episode.getByRole('button', { name: 'Back' }).click())
  expect(out.filter((left) => left > 30).length).toBeGreaterThan(3)
  await expect(episode).toHaveCount(0)
  step('pd-view: the switch bounces, and the parts of the table open')
  const list = title.locator('.td-lhead')
  await list.scrollIntoViewIfNeeded()
  const trip = await film(() => { const r = document.querySelector('.kow-segmented-glass').getBoundingClientRect(); return [Math.round(r.left * 10) / 10, Math.round(r.width * 10) / 10] }, () => title.locator('.kow-segmented [data-option="table"]').click(), 900)
  step(`glass ${JSON.stringify(trip.filter((_, i) => i % 3 === 0))}`)
  expect(Math.max(...trip.map(([, w]) => w))).toBeGreaterThan(42)
  await evidence(page, 'pd-table')
  await title.locator('.kow-segmented [data-option="list"]').click()
  await page.waitForTimeout(160)
  await evidence(page, 'pd-list-mid')
  await page.waitForTimeout(700)
  await evidence(page, 'pd-list')
  step('pd-library: Edit library is a drawer with folder tabs')
  await page.goto(app('/admin/library'))
  await page.waitForTimeout(1200)
  const id = await page.evaluate(async () => (await (await fetch('/api/v1/libraries')).json()).items?.[0]?.id)
  await page.goto(app(`/admin/library?edit=${id}`))
  const sheet = page.locator('.library-edit-modal')
  await expect(sheet).toBeVisible()
  await expect(sheet.locator('.kow-folder')).toBeVisible()
  await page.waitForTimeout(900)
  await evidence(page, 'pd-library-general')
  for (const name of ['Folders', 'Sharing']) {
    await sheet.getByRole('tab', { name }).click()
    await page.waitForTimeout(700)
    await evidence(page, `pd-library-${name.toLowerCase()}`)
  }
  await sheet.getByRole('button', { name: 'Cancel' }).click()
  await page.waitForTimeout(700)
  await expect(sheet).toHaveCount(0)
  await page.goto(app('/admin/users'))
  await page.waitForTimeout(1000)
  await page.getByRole('button', { name: 'Add User' }).first().click()
  await expect(page.locator('.drawer-bottom .kow-folder')).toBeVisible()
  await page.waitForTimeout(700)
  await evidence(page, 'pd-add-user')
  await page.locator('.drawer-bottom').getByRole('button', { name: 'Cancel' }).click()
  await expect(page.locator('.drawer-bottom')).toHaveCount(0)
  step('pd-tabs: the page comes in from the side of its tab')
  await page.goto(app('/'))
  await page.waitForTimeout(1200)
  for (const [name, sign] of [['Library', 1], ['Home', -1], ['Calendar', 1], ['Search', -1], ['Library', -1]]) {
    const shift = await film(() => {
      const el = document.querySelector('.canvas > .page') ?? document.querySelector('main')
      const s = el && getComputedStyle(el)
      return el ? [location.hash, parseFloat(s.translate) || 0, Math.round(s.opacity * 100) / 100, document.documentElement.scrollWidth - innerWidth] : null
    }, () => page.locator('.side-rail:visible').getByRole('link', { name: new RegExp(`^${name}`) }).click(), 600)
    const moved = shift.filter(Boolean).filter(([hash]) => hash === shift.at(-1)[0])
    step(`${name} ${JSON.stringify(moved.slice(0, 12))}`)
    expect(moved.some(([, x]) => x * sign > 4)).toBe(true)
    expect(Math.max(...shift.filter(Boolean).map(([, , , wide]) => wide))).toBeLessThanOrEqual(0)
    expect(moved.at(-1)[1]).toBe(0)
  }
  step('pd-sign-out: it asks first')
  await page.goto(app('/more'))
  await page.getByRole('button', { name: 'Sign Out' }).click()
  await expect(page.getByRole('alertdialog', { name: 'Sign Out?' })).toBeVisible()
  await page.waitForTimeout(400)
  await evidence(page, 'pd-sign-out')
  // A title with no place to break (a release's name) stays in the window.
  const edges = await page.evaluate(() => {
    document.querySelector('.confirm h2').textContent = 'Remove Silo.S01E10.Outside.2160p.ATVP.WEB-DL.DDP5.1.Atmos.DV.HDR.H.265-FLUX?'
    const { left, right } = document.querySelector('.confirm').getBoundingClientRect()
    return [left, innerWidth - right]
  })
  expect(edges).toEqual([20, 20])
  await evidence(page, 'pd-long-name')
  await page.getByRole('button', { name: 'Cancel' }).click()
  await expect(page.getByRole('alertdialog')).toHaveCount(0)
  step('pd-menu: a menu grows out of its button, and goes back faster')
  const menuFilm = (act, ms) => film(() => { const el = document.querySelector('.menu'); if (!el) return null; const s = getComputedStyle(el); return [parseFloat(s.scale) || 1, Math.round(s.opacity * 100) / 100, s.transformOrigin, Math.round(parseFloat(s.left)), Math.round(parseFloat(s.top))] }, act, ms)
  const menuTrip = async (name, trigger) => {
    const came = (await menuFilm(() => trigger.click(), 500)).filter(Boolean)
    step(`${name} in ${JSON.stringify(came.slice(0, 16))}`)
    expect(came[0][0]).toBeLessThan(0.99)
    expect(came.at(-1).slice(0, 2)).toEqual([1, 1])
    await evidence(page, `pd-menu-${name}`)
    const went = await menuFilm(() => page.mouse.click(5, 400), 400)
    step(`${name} out ${JSON.stringify(went.slice(0, 14))}`)
    expect(went.filter(Boolean).length).toBeGreaterThan(2)
    expect(went.at(-1)).toBe(null)
  }
  await page.goto(app('/library'))
  await page.waitForTimeout(1200)
  await menuTrip('phone', page.locator('.menu-trigger:visible').first())
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(app('/admin/library'))
  await page.waitForTimeout(1500)
  await menuTrip('desktop', page.locator('main .menu-trigger:visible').last())
  await page.locator('main .menu-trigger:visible').last().click()
  await page.waitForTimeout(60)
  await page.locator('main .menu-trigger:visible').last().evaluate((el) => el.click())
  await page.waitForTimeout(60)
  await page.locator('main .menu-trigger:visible').last().evaluate((el) => el.click())
  await page.waitForTimeout(500)
  await expect(page.getByRole('menu')).toHaveCount(1) // closed and opened again on its way
  await page.keyboard.press('Escape')
  await expect(page.locator('.menu')).toHaveCount(0)
  step('pd-desktop-view: list and table on a wide window')
  await page.goto(app('/'))
  await page.waitForTimeout(1500)
  await page.getByRole('link', { name: 'Details' }).or(page.getByRole('button', { name: 'Details' })).first().click()
  await page.waitForTimeout(2000)
  await page.locator('.td-lhead').scrollIntoViewIfNeeded()
  await page.waitForTimeout(500)
  await evidence(page, 'pd-wide-list')
  await page.locator('.td-lhead .kow-segmented [data-option="table"]').click()
  await page.waitForTimeout(130)
  await evidence(page, 'pd-wide-mid')
  await page.waitForTimeout(800)
  await evidence(page, 'pd-wide-table')
  await page.locator('.td-lhead .kow-segmented [data-option="list"]').click()
  await page.waitForTimeout(130)
  await evidence(page, 'pd-wide-mid-back')
}
