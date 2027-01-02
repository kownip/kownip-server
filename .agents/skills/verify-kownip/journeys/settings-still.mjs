// Feature map: features/settings-still.md. A control of a setting stays under the finger that uses it: nothing appears above it.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive settings-still   (and with --phone)

export default async function settingsStill({ page, app, expect, step, evidence, saveJson, state, phone }) {
  if (!state.fresh) throw new Error('run this journey on `launch --fresh`')
  if (!phone) await page.setViewportSize({ width: 1400, height: 900 })
  const moved = []
  /** Uses each control of the setting two times, on the same point of the screen, and says how far it moved after each. */
  const use = async (id, controls) => {
    const row = page.locator(`[data-setting="${id}"]`)
    for (const [name, control] of controls(row)) {
      await control.scrollIntoViewIfNeeded()
      await page.waitForTimeout(500)
      const target = (await control.evaluate((el) => el.matches('input'))) ? control.locator('xpath=..') : control
      const at = async () => { const b = await target.boundingBox(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 } }
      const from = await at()
      for (const time of [1, 2]) {
        if (phone) await page.touchscreen.tap(from.x, from.y)
        else await page.mouse.click(from.x, from.y)
        await page.waitForTimeout(700)
        const now = await at()
        moved.push({ setting: id, control: name, time, dx: Math.round(now.x - from.x), dy: Math.round(now.y - from.y) })
      }
    }
  }
  const switches = (row, names) => names.map((name) => [name, row.getByRole('switch', { name: new RegExp(`^${name}`) })])
  const radios = (row, names) => names.map((name) => [name, row.getByRole('radio', { name, exact: true })])
  const still = () => { saveJson('moved', moved); return expect(moved.filter((m) => Math.abs(m.dx) > 1 || Math.abs(m.dy) > 1), 'a control moved when it was used').toEqual([]) }
  const refuse = (key) => page.route(`**/me/preferences/${key}`, (r) => (r.request().method() === 'PUT' ? r.fulfill({ status: 500, body: '{}' }) : r.continue()))

  step('ss-glass: the switch, the presets and Reset of the glass buttons')
  await page.goto(app('/preferences/player'))
  await use('liquid-glass', (row) => switches(row, ['Liquid Glass']))
  await use('glass-preset', (row) => [...radios(row, ['Clear', 'Frosted', 'Balanced'])])
  await page.locator('[data-setting="liquid-glass"]').getByRole('switch').click({ force: true })
  await evidence(page, 'ss-glass')
  await page.locator('[data-setting="liquid-glass"]').getByRole('switch').click({ force: true })
  still()

  step('ss-blur: Blur strength and the two Reduce settings above it')
  await page.goto(app('/preferences/appearance?tab=effects'))
  await use('blur', (row) => radios(row, ['Low', 'High', 'Medium']))
  await use('reduce-transparency', (row) => radios(row, ['On', 'Follow System']))
  still()

  step('ss-badges: each switch, the position and the style, also when a change is not saved')
  await page.goto(app('/preferences/layout?tab=library'))
  const badges = (row) => [...switches(row, ['Quality', 'New', 'HDR', 'Star Rating in Discover']), ...radios(row, ['Bottom Left', 'Top Right', 'Light', 'Dark'])]
  await use('badges', badges)
  await refuse('badges')
  await use('badges', (row) => switches(row, ['HDR']))
  await expect(page.locator('[data-setting="badges"]').getByRole('alert')).toBeVisible()
  await evidence(page, 'ss-badges-refused')
  await page.unroute('**/me/preferences/badges')
  still()

  step('ss-home: the ticks of Home Rows and the banner switch, also when a move is not saved')
  await page.goto(app('/preferences/layout?tab=home'))
  await expect(page.locator('[data-setting="home-rows"] .ro-row').first()).toBeVisible()
  await use('home-rows', (row) => ['Continue Watching', 'Just Added'].map((name) => [name, row.getByRole('checkbox', { name: `${name} on Home` })]))
  await use('hero', (row) => switches(row, ['Hero Banner']))
  const order = page.locator('[data-setting="home-rows"]')
  await refuse('home')
  const list = order.locator('.ro-list')
  const grip = order.getByRole('button', { name: 'Move Just Added', exact: true })
  await grip.focus() // the browser scrolls to what gets the focus: do that before the list is measured
  await page.waitForTimeout(500)
  const top = (await list.boundingBox()).y
  await grip.press('ArrowUp')
  await expect(order.getByRole('alert')).toBeInViewport()
  await page.waitForTimeout(700)
  moved.push({ setting: 'home-rows', control: 'the list, move refused', time: 1, dx: 0, dy: Math.round((await list.boundingBox()).y - top) })
  await evidence(page, 'ss-home-refused')
  await page.unroute('**/me/preferences/home')
  still()
}
