// Feature map: features/my-requests-rail.md. My Requests in the app's side rail and in the account menu: directly after
// Library (Browse), in the same group, while the server has acquisition, and there from the first frame.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive my-requests-rail
const SETTING = 'KOWNIP_ACQUISITION_ENABLED'
const MEMBER = ['Back to Home', '-', 'Search', 'Library', 'My Requests', '-', 'Preferences']
const WIDE = { width: 1400, height: 900 }

export default async function myRequestsRail({ open, app, expect, step, evidence, api, restartMoss }) {
  const admin = await api('admin')
  const acquisition = async (on) => { await admin.patch('/api/v1/admin/config', { [SETTING]: on ? 'true' : 'false' }); await restartMoss() }
  const rail = (p) => p.locator('.side-rail-list > li').evaluateAll((all) => all.map((li) => li.querySelector(':scope > a')?.getAttribute('aria-label') ?? '-'))
  const link = (p) => p.locator('#main-nav').getByRole('link', { name: 'My Requests', exact: true })
  /** No animation is running: the menu is fully drawn. */
  const settled = (p) => p.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => {}))).then(() => {}))
  /** The open account menu in order, '-' for a divider. The first divider is below the person's name. */
  const menu = async (p) => {
    await p.getByRole('button', { name: /account/i }).first().click()
    const panel = p.getByRole('menu', { name: 'Account' })
    await expect(panel).toBeVisible()
    // A shortcut at the end of a row is hidden from screen readers and is not part of the name.
    return panel.locator('[role="menuitem"], [role="separator"]').evaluateAll((all) => all.map((el) => {
      if (el.getAttribute('role') === 'separator') return '-'
      const c = el.cloneNode(true)
      c.querySelectorAll('[aria-hidden="true"]').forEach((x) => x.remove())
      return c.textContent.trim()
    }).join(' '))
  }

  step('mr-on: with acquisition, a member has it under Library, also with the libraries unfolded')
  await acquisition(true)
  const page = await open('viewer', { viewport: WIDE })
  await page.goto(app('/library'))
  await expect.poll(() => rail(page)).toEqual(MEMBER)
  const box = async (l) => (await l.boundingBox())
  const above = await box(page.locator('.side-rail-sub').first())
  expect((await box(link(page))).y, 'below the library tree').toBeGreaterThanOrEqual(above.y + above.height - 1)
  await evidence(page, 'rail-1400-expanded')

  step('mr-current: the item opens the page and is the current one')
  await link(page).click()
  await expect(page).toHaveURL(/#\/requests$/)
  await expect(link(page)).toHaveAttribute('aria-current', 'page')
  await expect(page.locator('#main-nav a[aria-current="page"]')).toHaveCount(1)
  await page.waitForTimeout(500) // the glass slides to it
  await evidence(page, 'rail-1400-requests')
  await page.goto(app('/search'))
  await link(page).hover()
  await evidence(page, 'rail-1400-hover')

  step('mr-collapsed: the collapsed rail has it too, with its accessible name')
  await page.getByRole('button', { name: 'Collapse sidebar' }).click()
  await page.mouse.move(700, 500)
  await page.waitForTimeout(600)
  expect(await rail(page)).toEqual(MEMBER)
  await evidence(page, 'rail-1400-collapsed')
  await link(page).hover()
  await page.waitForTimeout(600)
  await evidence(page, 'rail-1400-collapsed-hover')
  await page.getByRole('button', { name: 'Collapse sidebar' }).click()

  step('mr-first-frame: after a reload it is there before the server answers')
  let release = () => {}
  const held = new Promise((r) => { release = r })
  await page.route('**/api/v1/server', async (route) => { await held; await route.continue() })
  await page.goto(app('/library'))
  await page.reload()
  await expect(page.locator('#main-nav')).toBeVisible()
  expect(await rail(page)).toEqual(MEMBER)
  release()
  await page.unrouteAll({ behavior: 'wait' })
  await expect.poll(() => rail(page)).toEqual(MEMBER)

  step('mr-menu: the account menu, for a member and an administrator, in the app and in the portal')
  await page.goto(app('/library'))
  expect(await menu(page)).toBe('- Search Browse My Requests - Preferences - Sign Out')
  await settled(page)
  await evidence(page, 'account-menu-member-1400')
  const boss = await open('admin', { viewport: WIDE })
  await boss.goto(app('/library'))
  await expect.poll(() => rail(boss)).toEqual([...MEMBER, 'Server Settings'])
  expect(await menu(boss)).toBe('- Search Browse My Requests - Preferences - Server Settings - Sign Out')
  await settled(boss)
  await evidence(boss, 'account-menu-admin-1400')
  await boss.goto(app('/admin/'))
  await expect.poll(() => rail(boss), { message: "the portal's own rail" }).toContain('Users')
  expect(await rail(boss)).not.toContain('My Requests')
  expect(await menu(boss)).toContain('- Search Browse My Requests - Preferences')
  await settled(boss)
  await evidence(boss, 'account-menu-portal-1400')

  step('mr-ultrawide and mr-phone')
  const wide = await open('viewer', { viewport: { width: 3440, height: 1440 } })
  await wide.goto(app('/library'))
  await expect.poll(() => rail(wide)).toEqual(MEMBER)
  await evidence(wide, 'rail-3440')
  const phone = await open('viewer', { phone: true })
  await phone.goto(app('/library'))
  await expect(phone.getByRole('link', { name: 'Library' }).first()).toBeVisible()
  await expect(phone.getByRole('link', { name: 'My Requests' })).toHaveCount(0)
  await evidence(phone, 'phone-390')

  step('mr-off: without acquisition no item and no empty group, also on the first frame after')
  await acquisition(false)
  await page.goto(app('/library'))
  await page.reload()
  const without = MEMBER.filter((x) => x !== 'My Requests')
  await expect.poll(() => rail(page)).toEqual(without)
  expect(await menu(page)).toBe('- Search Browse - Preferences - Sign Out')
  await evidence(page, 'rail-1400-acquisition-off')
}
