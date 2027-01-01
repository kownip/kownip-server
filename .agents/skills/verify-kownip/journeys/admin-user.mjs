// Feature map: features/admin-user.md. The viewer plays a film; the admin opens the viewer's page from the Users table,
// reads every tab at ultrawide, desktop and phone, and changes the account there.
// Run: node <skill>/bin/verify-kownip.mjs launch --fresh, then drive admin-user
const TABS = ['Overview', 'Profiles', 'Access & Limits', 'Sign-in', 'Activity', 'Downloads', 'Preferences']
const VIEWPORTS = [['ultrawide', { width: 2560, height: 1080 }], ['desktop', { width: 1440, height: 900 }], ['tablet', { width: 900, height: 1000 }], ['phone', null]]
const BROKEN = /^(Not found|No such user|Couldn't load.*|Could not load.*|Something went wrong.*)$/m

// The crumb's chevron has 4px of empty space at its left, so the link starts 4px before the page's edge on purpose.
/** Layout faults of the user page, read from the drawn page: what runs out of its box, text cut without an ellipsis,
    and glass in the content (MATERIALS.md: glass is for floating chrome, and the `control` material for a control). */
function faults() {
  const root = document.querySelector('.user-page')
  if (!root) return ['no user page']
  const out = []
  const name = (el) => `${el.tagName.toLowerCase()}.${[...el.classList].join('.')} "${(el.textContent ?? '').trim().slice(0, 40)}"`
  const scroller = (el) => { for (let p = el.parentElement; p && p !== root; p = p.parentElement) if (/auto|scroll/.test(getComputedStyle(p).overflowX)) return true; return false }
  const edge = root.getBoundingClientRect()
  // The page is zoomed by --hero-scale above the phone layout (Shell.css, since #77); the crumb's chevron hangs 4 page
  // pixels left of the page by design, which is 4 times the zoom on the screen.
  const hang = 4 * (root.currentCSSZoom ?? 1) + 0.5
  for (const el of root.querySelectorAll('*')) {
    if (!el.checkVisibility() || el.closest('svg, .ins-sr')) continue
    const style = getComputedStyle(el)
    const box = el.getBoundingClientRect()
    if (style.backdropFilter !== 'none' && el.dataset.material !== 'control') out.push(`glass in the content: ${name(el)}`)
    if (!scroller(el) && (box.right > edge.right + 1 || box.left < edge.left - hang) && box.width > 1) out.push(`out of the page: ${name(el)}`)
    if (el.scrollWidth > el.clientWidth + 1 && el.clientWidth > 1 && style.overflowX === 'hidden' && style.textOverflow !== 'ellipsis' && !el.matches('input') && el.textContent.trim()) out.push(`cut without an ellipsis: ${name(el)}`)
    if (el.matches('button, a.btn') && !el.closest('label') && box.height > 0 && box.height < 24) out.push(`small target (${Math.round(box.height)}px): ${name(el)}`)
  }
  for (const list of root.querySelectorAll('.ins-kpis, .ins-pair')) {
    const { rowGap, columnGap } = getComputedStyle(list)
    if (rowGap !== columnGap) out.push(`uneven gaps ${rowGap} and ${columnGap}: ${name(list)}`)
  }
  return out
}

export default async function adminUser({ page, open, app, api, expect, step, evidence, saveJson }) {
  const admin = await api('admin')
  const viewer = await api('viewer')

  step('usr-data: the viewer saves a preference and plays Test Movie')
  await viewer.put('/api/v1/me/preferences/playback', { value: { version: 1, seek_seconds: 30, quality: '1080p', autoplay_next_episode: true } })
  await viewer.put('/api/v1/me/preferences/recent-searches', { value: { version: 1, items: ['a private search'] } })
  const films = (await admin.get('/api/v1/libraries')).items.find((l) => l.kind === 'movies')
  const movie = (await admin.get(`/api/v1/libraries/${films.id}/titles`)).items.find((i) => i.title === 'Test Movie')
  await page.goto(app(`/title/${movie.id}`))
  await page.getByRole('button', { name: /^(Play|Resume|Continue|Watch again)/ }).first().click()
  const me = (await admin.get('/api/v1/admin/users')).items.find((u) => !u.is_admin)
  let history
  await expect.poll(async () => {
    history = await admin.get(`/api/v1/admin/insights/history?user_id=${me.id}`)
    return history.items[0]?.watch_ms ?? 0
  }, { timeout: 90_000, intervals: [3000] }).toBeGreaterThan(0)
  saveJson('usr-data.history', history)
  saveJson('usr-data.user', me)
  saveJson('usr-data.addresses', await admin.get(`/api/v1/admin/users/${me.id}/addresses`))
  const preferences = await admin.get(`/api/v1/admin/users/${me.id}/preferences`)
  saveJson('usr-data.preferences', preferences)
  expect(preferences.items.map((i) => i.key)).not.toContain('recent-searches')

  // Every width is read before the check, so one run shows all that is wrong.
  const found = []
  for (const [device, size] of VIEWPORTS) {
    step(`usr-tabs: the page from the Users table, every tab at ${device}`)
    const p = await open('admin', { phone: device === 'phone' })
    if (size) await p.setViewportSize(size)
    const problems = []
    p.on('pageerror', (e) => problems.push(`script error: ${String(e).split('\n')[0]}`))
    p.on('console', (m) => { if (m.type() === 'error' && !/404|409/.test(m.text())) problems.push(`console: ${m.text().split('\n')[0]}`) })
    p.on('response', (r) => { if (r.status() >= 400 && r.url().includes('/api/v1/admin/')) problems.push(`${r.status()} ${new URL(r.url()).pathname}`) })
    await p.goto(app('/admin/users'))
    await p.getByRole('table', { name: 'Users' }).getByText(me.display_name, { exact: true }).click()
    await expect(p).toHaveURL(new RegExp(`/admin/users/${me.id}$`))
    await expect(p.getByRole('heading', { name: me.display_name, level: 1 })).toBeVisible()
    for (const tab of TABS) {
      await p.getByRole('tab', { name: tab, exact: true }).click()
      await p.waitForLoadState('networkidle', { timeout: 4000 }).catch(() => {})
      await p.waitForTimeout(500)
      const text = await p.locator('main').innerText()
      if (BROKEN.test(text)) problems.push(`${tab}: ${text.match(BROKEN)[0]}`)
      for (const fault of await p.evaluate(faults)) problems.push(`${tab} at ${device}: ${fault}`)
      await evidence(p, `usr-tabs.${device}.${tab.toLowerCase().replace(/\W+/g, '-')}`)
    }
    found.push(...problems)
    await p.close()
  }
  saveJson('usr-tabs.problems', found)
  expect(found).toEqual([])

  step('usr-reload: a tab is in the address, so a reload keeps it')
  const p = await open('admin', { viewport: { width: 1440, height: 900 } })
  await p.goto(app(`/admin/users/${me.id}?tab=preferences`))
  await expect(p.getByRole('tab', { name: 'Preferences' })).toHaveAttribute('aria-selected', 'true')
  await expect(p.getByText('30 seconds')).toBeVisible()
  await expect(p.getByText('a private search')).toHaveCount(0)

  step('usr-edit: a new display name is kept while another tab is open, then saved')
  await p.getByRole('tab', { name: 'Access & Limits' }).click()
  await p.getByLabel('Display Name').fill('Verified Viewer')
  await p.getByRole('tab', { name: 'Overview' }).click()
  await p.getByRole('tab', { name: 'Access & Limits' }).click()
  await expect(p.getByLabel('Display Name')).toHaveValue('Verified Viewer')
  await evidence(p, 'usr-edit.draft')
  await p.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(p.getByRole('heading', { name: 'Verified Viewer', level: 1 })).toBeVisible()
  expect((await admin.get(`/api/v1/admin/users/${me.id}`)).display_name).toBe('Verified Viewer')

  step('usr-disable: Disable asks first; the page then shows the account as disabled, and Enable brings it back')
  await p.getByRole('button', { name: /^More Actions for/ }).click()
  await p.getByRole('menuitem', { name: /Disable/ }).click()
  await evidence(p, 'usr-disable.confirm')
  await p.getByRole('alertdialog').getByRole('button', { name: 'Disable' }).click()
  await expect(p.getByText('Disabled', { exact: true }).first()).toBeVisible()
  expect((await admin.get(`/api/v1/admin/users/${me.id}`)).disabled).toBe(true)
  await evidence(p, 'usr-disable.done')
  await p.getByRole('button', { name: /^More Actions for/ }).click()
  await p.getByRole('menuitem', { name: /Enable/ }).click()
  await expect(p.getByText('Active', { exact: true }).first()).toBeVisible()
  await admin.patch(`/api/v1/admin/users/${me.id}`, { display_name: me.display_name })

  step('usr-missing: an unknown account says so')
  await p.goto(app('/admin/users/nobody'))
  await expect(p.getByText('No such user')).toBeVisible()
  await evidence(p, 'usr-missing')
}
