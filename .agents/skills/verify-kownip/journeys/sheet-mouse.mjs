// Feature map: features/sheet-mouse.md. In a narrow window with a mouse, every link and button of a bottom sheet gets its own click,
// and the sheet still closes when the mouse drags it down.
// Run: node <skill>/bin/verify-kownip.mjs drive sheet-mouse
export default async function sheetMouse({ open, api, app, expect, step, evidence, saveJson }) {
  const viewer = await api('viewer')
  // Narrow, with a mouse and no touch.
  const narrow = async (who) => {
    page = await open(who, { phone: false, viewport: { width: 390, height: 844 } })
    page.setDefaultTimeout(15_000)
    sheet = page.locator('.drawer-bottom').last()
  }
  let page
  let sheet
  await narrow('viewer')
  const settled = async () => {
    await expect(sheet).toBeVisible()
    let last
    await expect.poll(async () => { const at = JSON.stringify(await sheet.boundingBox()); const same = at === last; last = at; return same }, { intervals: [250] }).toBe(true)
  }
  /** Presses each visible control with the mouse and reads which element the browser gives the click to. The click does nothing. */
  const pressAll = async (name) => {
    await settled()
    await page.evaluate(() => {
      window.__clicked = undefined
      window.__trap = (e) => { window.__clicked = e.target; e.preventDefault(); e.stopImmediatePropagation() }
      window.addEventListener('click', window.__trap, true)
    })
    const controls = await sheet.locator('a, button').all()
    const lost = []
    const pressed = []
    for (const control of controls) {
      if (!(await control.isVisible()) || (await control.isDisabled())) continue
      await control.scrollIntoViewIfNeeded()
      const box = await control.boundingBox()
      const at = { x: box.x + box.width / 2, y: box.y + box.height / 2 }
      // Under something else (a floating close button): not this control's press.
      if (!(await control.evaluate((el, p) => el.contains(document.elementFromPoint(p.x, p.y)), at))) continue
      await page.mouse.move(at.x, at.y)
      await page.mouse.down()
      await page.mouse.up()
      const label = await control.evaluate((el) => `${el.tagName.toLowerCase()} ${(el.getAttribute('aria-label') ?? el.textContent).trim().slice(0, 40)}`)
      pressed.push(label)
      if (!(await control.evaluate((el) => { const got = window.__clicked; window.__clicked = undefined; return got instanceof Node && el.contains(got) }))) lost.push(label)
    }
    await page.evaluate(() => window.removeEventListener('click', window.__trap, true))
    saveJson(`${name}.pressed`, { pressed, lost })
    await evidence(page, name)
    expect(pressed.length, `${name}: controls to press`).toBeGreaterThan(0)
    expect(lost, `${name}: controls that did not get their click`).toEqual([])
  }
  /** The mouse takes the sheet by its grab bar and pulls it down. */
  const dragAway = async () => {
    await sheet.locator('.drawer-body').evaluate((el) => { el.scrollTop = 0 })
    const count = await page.locator('.drawer-bottom').count()
    const bar = await sheet.locator('.drawer-grab').boundingBox()
    await page.mouse.move(bar.x + bar.width / 2, bar.y + bar.height / 2)
    await page.mouse.down()
    await page.mouse.move(195, 500, { steps: 12 })
    await page.mouse.up()
    await expect(page.locator('.drawer-bottom')).toHaveCount(count - 1)
  }

  step('sm-search: the details sheet of a search hit, and its Open link')
  const card = async () => {
    await page.goto(app('/search?q=apothecary'))
    await page.getByRole('region', { name: 'In your library', exact: true }).getByRole('button').first().click()
  }
  await card()
  await expect(sheet.getByRole('link', { name: 'Open', exact: true })).toBeVisible()
  await pressAll('sm-search')
  await dragAway()
  await card()
  await settled()
  await sheet.getByRole('link', { name: 'Open', exact: true }).click()
  await expect(page).toHaveURL(/#\/title\//)

  const { items: [series] } = await viewer.get('/api/v1/search?q=Apothecary&kind=series')
  const { items: episodes } = await viewer.get(`/api/v1/series/${series.id}/episodes`)
  const going = episodes.find((e) => e.season_number === 1 && e.number === 2)
  await viewer.put(`/api/v1/items/${going.id}/progress`, { position_ms: 60_000, duration_ms: 1_400_000, watched: false })

  step('sm-episode: the page of an episode')
  await page.goto(app(`/title/${series.id}`))
  await page.locator('.td-pep-btn').first().click()
  const title = sheet
  sheet = page.locator('.td-sheet') // a page: it has no grab bar, and Back closes it
  await pressAll('sm-episode')
  await sheet.getByRole('button', { name: 'Back' }).click()
  await expect(sheet).toHaveCount(0)
  sheet = title

  step('sm-title: a title page in a sheet')
  await page.goto(app('/'))
  await page.locator('.hm-shelf').filter({ hasNot: page.getByRole('heading', { name: 'Continue watching' }) }).locator('.hm-open').first().click()
  await expect(page.locator('.td-sheet-page')).toBeVisible()
  await pressAll('sm-title')
  await dragAway()

  step('sm-admin: Add user')
  await narrow('admin')
  await page.goto(app('/admin/users'))
  await page.getByRole('button', { name: /add user/i }).first().click()
  await pressAll('sm-admin')
  await dragAway()
}
