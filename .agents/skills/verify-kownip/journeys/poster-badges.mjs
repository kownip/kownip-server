// Feature map: features/poster-badges.md. The badges on posters: their settings, and what the posters of Home show at once, at the
// first paint, on a new browser, for another user, and together with the banner off, a custom order and Blur strength.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive poster-badges   (and with --phone)

/** Records each different set of badges that the posters of Home show, from the first frame on. */
const watchBadges = () => {
  const seen = (window.__badges = [])
  const look = () => {
    const posters = [...document.querySelectorAll('.hm-main .poster-art')]
    const now = JSON.stringify({
      hero: !!document.querySelector('.hm-main .hero'),
      first: document.querySelector('.hm-main h2')?.textContent ?? '',
      posters: posters.length > 0,
      layers: [...new Set(posters.map((p) => p.querySelector('.pb')).filter(Boolean).map((l) => `${l.dataset.corner} ${l.dataset.look}`))],
      badges: [...new Set(posters.flatMap((p) => [...p.querySelectorAll('.pb-badge')].map((b) => b.dataset.badge)))].sort(),
    })
    if (seen.at(-1) !== now) seen.push(now)
    requestAnimationFrame(look)
  }
  requestAnimationFrame(look)
}
const frames = (page) => page.evaluate(() => window.__badges.map((f) => JSON.parse(f)))

export default async function posterBadges({ page, open, app, expect, step, evidence, saveJson, api, state, phone }) {
  if (!state.fresh) throw new Error('run this journey on `launch --fresh`')
  const size = phone ? '390' : '1400'
  const view = phone ? { phone: true } : { viewport: { width: 1400, height: 900 } }
  const viewer = await api('viewer')
  const admin = await api('admin')
  const put = (key, value) => viewer.put(`/api/v1/me/preferences/${key}`, { value: { version: 1, ...value } })
  const stored = async () => (await viewer.get('/api/v1/me/preferences/badges')).value
  const quiet = (p) => p.addInitScript(() => localStorage.setItem('kow.tip.slash', '1')) // the one-time "/" tip covers Home
  /** The badges of the first poster on Home that has some. */
  const shown = (p) => p.locator('.hm-main .poster-art').filter({ has: p.locator('.pb') }).first().locator('.pb-badge').evaluateAll((all) => all.map((b) => b.dataset.badge))
  const layer = (p) => p.locator('.hm-main .poster-art .pb').first()
  const settled = async (p) => { await expect(p.locator('.hm-main [aria-busy="true"]')).toHaveCount(0); await p.waitForTimeout(700) }

  const facts = (await viewer.get('/api/v1/rows/just_added?limit=40')).items.map((t) => ({ title: t.title, ...t.badges }))
  saveJson(`facts-${size}`, facts)
  if (!facts.some((t) => t.resolution)) throw new Error('precondition: no title with a resolution')
  await put('home', {})
  await put('badges', {})
  await quiet(page)
  await page.addInitScript(watchBadges)
  if (!phone) await page.setViewportSize({ width: 1400, height: 900 })

  step('bd-home: the posters of Home show the badges that are on at first')
  await page.goto(app('/'))
  await settled(page)
  await expect(layer(page)).toHaveAttribute('data-corner', 'top-right')
  expect((await shown(page)).every((b) => ['resolution', 'unwatched', 'new'].includes(b))).toBe(true)
  await evidence(page, `home-default-${size}`)

  step('bd-settings: a switch, a move, the position and the style change the picture and the open Home at once')
  const settings = await page.context().newPage()
  await settings.addInitScript(() => localStorage.setItem('kow.rail', 'closed')) // a collapsed side rail shows tips (bd-blur)
  if (!phone) await settings.setViewportSize({ width: 1400, height: 900 })
  await settings.goto(app('/preferences/layout?tab=library'))
  const row = settings.locator('[data-setting="badges"]')
  const picture = row.locator('.bdg-card').first().locator('.pb-badge')
  const pictureIds = () => picture.evaluateAll((all) => all.map((b) => b.dataset.badge))
  await row.scrollIntoViewIfNeeded()
  expect(await pictureIds()).toEqual(['resolution', 'new'])
  await row.getByRole('switch', { name: /^New/ }).click()
  await row.getByRole('switch', { name: /^Age rating/ }).click()
  await row.getByRole('button', { name: 'Move Age rating up' }).click()
  await row.getByRole('button', { name: 'Move Age rating up' }).click()
  await expect(row.getByRole('status')).toHaveText('Age rating is now 1 of 3.')
  await expect.poll(pictureIds).toEqual(['content_rating', 'resolution'])
  await row.getByRole('radio', { name: 'Bottom left' }).click()
  await row.getByRole('radio', { name: 'Light' }).click()
  await expect.poll(stored).toEqual({ version: 1, show: ['content_rating', 'resolution', 'unwatched'], corner: 'bottom-left', look: 'light' })
  await expect(layer(page)).toHaveAttribute('data-corner', 'bottom-left')
  await expect(layer(page)).toHaveAttribute('data-look', 'light')
  await settings.waitForTimeout(700)
  await evidence(settings, `settings-${size}`, { fullPage: true })
  await evidence(page, `home-light-${size}`)

  step('bd-joined: the banner off, a custom order and the badges, together, on the open Home and in every frame of a reload')
  const libraries = (await viewer.get('/api/v1/libraries')).items
  const films = libraries.find((l) => l.name === 'Films')
  await put('home', { heroBanner: false, rowOrder: 'custom', customOrder: [`library:${films.id}`, 'row:just_added', 'row:continue'] })
  await expect(page.locator('.hm-main .hero')).toHaveCount(0)
  await expect(page.locator('.hm-main h2').first()).toHaveText('Films')
  const right = (all, name) => {
    saveJson(`frames-${name}-${size}`, all)
    const drawn = all.filter((f) => f.posters)
    expect(drawn.length, 'Home drew posters').toBeGreaterThan(0)
    expect(all.filter((f) => f.hero), 'no banner in any frame').toEqual([])
    expect(drawn.filter((f) => f.first !== 'Films'), 'the person\'s order in each frame').toEqual([])
    expect([...new Set(drawn.flatMap((f) => f.layers))], 'one place and one style in each frame').toEqual(['bottom-left light'])
    expect(all.filter((f) => f.badges.includes('new')), 'no badge that is off').toEqual([])
  }
  await page.reload()
  await settled(page)
  right(await frames(page), 'reload')
  await evidence(page, `home-joined-${size}`)
  // A badge stays in its poster, and none lies over another shelf.
  const out = await page.evaluate(() => [...document.querySelectorAll('.hm-main .poster-art')].flatMap((p) => {
    const a = p.getBoundingClientRect()
    return [...p.querySelectorAll('.pb-badge')].map((b) => b.getBoundingClientRect()).filter((b) => b.left < a.left || b.right > a.right || b.bottom > a.bottom)
  }).length)
  expect(out).toBe(0)

  step('bd-new-browser: a new browser shows neither the first badges nor the banner, also when one of the two answers comes late')
  for (const late of ['none', 'home', 'badges']) {
    const p = await open('viewer', view)
    await quiet(p)
    await p.addInitScript(watchBadges)
    await p.route(`**/me/preferences/${late}`, async (r) => { await new Promise((done) => { setTimeout(done, 2000) }); await r.continue() })
    await p.goto(app('/'))
    await expect(layer(p)).toHaveAttribute('data-look', 'light')
    await settled(p)
    right(await frames(p), `new-browser-late-${late}`)
    await p.context().close()
  }

  step('bd-off: with the switch off no poster has a badge, in any frame of a new browser')
  await row.getByRole('switch', { name: 'Badges', exact: true }).click()
  await expect(page.locator('.hm-main .pb')).toHaveCount(0)
  await expect.poll(async () => (await stored()).enabled).toBe(false)
  {
    const p = await open('viewer', view)
    await quiet(p)
    await p.addInitScript(watchBadges)
    await p.route('**/me/preferences/badges', async (r) => { await new Promise((done) => { setTimeout(done, 2000) }); await r.continue() })
    await p.goto(app('/'))
    await expect(p.locator('.hm-main .poster-art').first()).toBeVisible()
    await p.waitForTimeout(2500)
    const seen = await frames(p)
    saveJson(`frames-off-${size}`, seen)
    expect(seen.filter((f) => f.badges.length)).toEqual([])
    await p.context().close()
  }

  step('bd-refused: a save that fails is taken back and says so')
  await settings.route('**/me/preferences/badges', (r) => (r.request().method() === 'PUT' ? r.fulfill({ status: 500, body: '{}' }) : r.continue()))
  await row.getByRole('switch', { name: 'Badges', exact: true }).click()
  await expect(row.getByRole('alert')).toBeVisible()
  await expect(row.getByRole('switch', { name: 'Badges', exact: true })).not.toBeChecked()
  await evidence(settings, `settings-refused-${size}`)
  await settings.unroute('**/me/preferences/badges')
  await row.getByRole('switch', { name: 'Badges', exact: true }).click()
  await expect(row.getByRole('alert')).toHaveCount(0)
  await row.getByRole('button', { name: 'Reset badges' }).click()
  await expect.poll(stored).toEqual({ version: 1, enabled: true, show: ['resolution', 'unwatched', 'new'], corner: 'top-right', look: 'dark' })

  step('bd-blur: each Blur strength leaves the badges as they are, and the tip of the side rail and the previews can be read')
  const blurOf = (l) => l.evaluate((el) => getComputedStyle(el).backdropFilter)
  const blurs = {}
  for (const strength of ['Low', 'Medium', 'High']) {
    await settings.goto(app('/preferences/appearance?tab=effects'))
    await settings.locator('[data-setting="blur"]').getByRole('radio', { name: strength }).click()
    await page.bringToFront()
    await settled(page)
    const badge = page.locator('.hm-main .pb-badge').first()
    blurs[strength] = { badge: await blurOf(badge), color: await badge.evaluate((el) => getComputedStyle(el).backgroundColor) }
    await evidence(page, `home-blur-${strength.toLowerCase()}-${size}`)
    for (const tab of ['home', 'library']) {
      await settings.goto(app(`/preferences/layout?tab=${tab}`))
      await expect(settings.locator('.kow-set-row').first()).toBeVisible()
      if (!phone) { // Home has no side rail on a desktop, and the settings have one
        await settings.mouse.move(900, 450)
        await settings.locator('.side-rail-list a[data-rail-tip]').nth(1).hover()
        const tip = settings.locator('.side-rail-tip[data-on]')
        await expect(tip).toHaveCSS('opacity', '1')
        blurs[strength].tip = { blur: await blurOf(tip), background: await tip.evaluate((el) => getComputedStyle(el).backgroundColor) }
      }
      await settings.waitForTimeout(700)
      await evidence(settings, `layout-${tab}-blur-${strength.toLowerCase()}-${size}`)
    }
  }
  saveJson(`blur-${size}`, blurs)
  expect(new Set(Object.values(blurs).map((b) => `${b.badge} ${b.color}`)).size).toBe(1)
  expect(blurs.Low.badge).toBe('none')
  if (!phone) expect(new Set(Object.values(blurs).map((b) => `${b.tip.blur} ${b.tip.background}`)).size, 'the tip follows Blur strength').toBe(3)

  step('bd-user: another user on the same browser has their own badges, in every frame')
  await put('badges', { look: 'accent', corner: 'top-left' })
  await page.reload()
  await expect(layer(page)).toHaveAttribute('data-look', 'accent')
  const other = { username: 'badgesother', password: 'badgesotherpass1234' }
  const second = (await admin.get('/api/v1/admin/users')).items.find((u) => u.username === other.username) ?? await admin.post('/api/v1/admin/users', other)
  await admin.put(`/api/v1/admin/users/${second.id}/libraries`, { library_ids: [films.id] })
  await page.context().request.post(`${state.appUrl}/api/v1/auth/logout`)
  expect((await page.context().request.post(`${state.appUrl}/api/v1/auth/login`, { data: other })).ok()).toBe(true)
  await page.reload()
  await expect(layer(page)).toHaveAttribute('data-look', 'dark')
  await settled(page)
  const theirs = await frames(page)
  saveJson(`frames-other-user-${size}`, theirs)
  expect([...new Set(theirs.flatMap((f) => f.layers))]).toEqual(['top-right dark'])
  // moss got no document for a person who chose nothing.
  expect((await page.context().request.get(`${state.appUrl}/api/v1/me/preferences/badges`)).status()).toBe(404)
  await put('home', {})
  await put('badges', {})
}
