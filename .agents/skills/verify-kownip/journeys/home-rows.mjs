// Feature map: features/home-rows.md. Preferences > Layout > Home: Hero Banner and Home Rows, and what Home
// does with them: at once, in another tab, at the first paint, for a new sign-in and for another user.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive home-rows   (and with --phone)
import { cpSync, mkdirSync } from 'node:fs'
import { join } from 'node:path'

const EXTRA = 12
const extraName = (i) => `Extra ${String(i + 1).padStart(2, '0')}`

/** Twelve more libraries with a film of a TMDB collection in each, a second viewer who sees only Films, and a film that the viewer
    started. A second run on the same launch finds them there. */
async function setUp({ api, state, expect }) {
  const admin = await api('admin')
  const viewer = await api('viewer')
  const all = async () => (await admin.get('/api/v1/libraries')).items
  const films = (await all()).find((l) => l.name === 'Films')
  for (let i = 0; i < EXTRA; i++) {
    if ((await all()).some((l) => l.name === extraName(i))) continue
    const root = join(state.root, 'extra', extraName(i))
    for (const film of ['Batman (1989)', 'Batman Returns (1992)']) {
      mkdirSync(join(root, film), { recursive: true })
      cpSync(join(state.root, 'films/Test Movie (2020)/Test Movie (2020).mp4'), join(root, film, `${film}.mp4`))
    }
    const lib = await admin.post('/api/v1/libraries', { name: extraName(i), kind: 'movies', root_path: root })
    await admin.post(`/api/v1/libraries/${lib.id}/scan`)
  }
  const libraries = await all()
  const me = await viewer.get('/api/v1/auth/me')
  await admin.put(`/api/v1/admin/users/${me.id}/libraries`, { library_ids: libraries.map((l) => l.id) })
  const other = { username: 'onlyfilms', password: 'onlyfilmspass1234' }
  const users = (await admin.get('/api/v1/admin/users')).items
  const second = users.find((u) => u.username === other.username) ?? await admin.post('/api/v1/admin/users', other)
  await admin.put(`/api/v1/admin/users/${second.id}/libraries`, { library_ids: [films.id] })
  await expect.poll(async () => (await viewer.get('/api/v1/rows/just_added?limit=40&looked_up=true')).items.length, { timeout: 240_000, intervals: [1000] }).toBeGreaterThan(10)
  await expect.poll(async () => (await viewer.get('/api/v1/collections?limit=6')).items.length, { timeout: 120_000 }).toBe(6)
  const film = (await viewer.get(`/api/v1/libraries/${films.id}/titles`)).items[0]
  await viewer.put(`/api/v1/items/${film.id}/progress`, { position_ms: 8000, duration_ms: 20000 })
  await expect.poll(async () => (await viewer.get('/api/v1/continue-watching')).items.length).toBeGreaterThan(0)
  await viewer.put('/api/v1/me/preferences/home', { value: { version: 1 } })
  return { admin, viewer, libraries, films, other }
}

/** Records what Home draws in each frame from the first one: the banner, and the names of its rows that are in the window. */
const watchFrames = () => {
  const seen = (window.__frames = [])
  const look = () => {
    const names = [...document.querySelectorAll('.hm-main h2')].map((h) => h.textContent).filter(Boolean)
    const now = JSON.stringify({ hero: !!document.querySelector('.hm-main .hero'), names: names.slice(0, 5) })
    if (seen.at(-1) !== now) seen.push(now)
    requestAnimationFrame(look)
  }
  requestAnimationFrame(look)
}
const frames = (page) => page.evaluate(() => window.__frames.map((f) => JSON.parse(f)))

export default async function homeRows({ page, open, app, expect, step, evidence, saveJson, api, state, phone }) {
  if (!state.fresh) throw new Error('run this journey on `launch --fresh`')
  const size = phone ? '390' : '1400'
  const { viewer, admin, libraries, films, other } = await setUp({ api, state, expect })
  const stored = async () => (await viewer.get('/api/v1/me/preferences/home')).value
  const shelves = (p) => p.locator('.hm-main h2').allTextContents()
  const ready = async (p) => { await expect(p.locator('.hm-main [aria-busy="true"]')).toHaveCount(0); await p.waitForTimeout(700) }
  const banner = (p) => p.locator('.hm-main .hero').getByRole('button', { name: /^(Resume|Play)/ }).first()
  const quiet = (p) => p.addInitScript(() => localStorage.setItem('kow.tip.slash', '1')) // the one-time "/" tip covers Home
  await quiet(page)
  if (!phone) await page.setViewportSize({ width: 1400, height: 900 })

  step('hr-before: Home as it was, with the banner and the default order')
  const requests = []
  page.on('request', (r) => { if (r.url().includes('/api/v1/')) requests.push(r.url().replace(/^.*\/api\/v1/, '')) })
  await page.goto(app('/'))
  await expect(banner(page)).toBeVisible()
  await ready(page)
  const standard = await shelves(page)
  expect(standard.slice(0, 2)).toEqual(['Continue Watching', 'Just Added'])
  await evidence(page, `home-default-${size}`)

  const settings = await page.context().newPage()
  if (!phone) await settings.setViewportSize({ width: 1400, height: 900 })
  await settings.goto(app('/preferences/layout'))
  const list = settings.getByRole('list', { name: 'Rows of Home' })
  const names = () => list.locator('.ro-name').allTextContents()
  const tick = (name) => list.locator('li', { has: settings.getByRole('checkbox', { name: `${name} on Home`, exact: true }) }).locator('.ro-pick')

  step('hr-list: one list has every row that Home can show, by name, ticked, with the handle at the right edge')
  await expect(settings.getByRole('switch', { name: 'Hero Banner' })).toBeChecked()
  await expect(settings.getByText('Row scrolling')).toHaveCount(0)
  await expect(list).toBeVisible()
  await list.scrollIntoViewIfNeeded()
  await settings.waitForTimeout(900)
  const first = await names()
  expect(first.slice(0, 3)).toEqual(['Continue Watching', 'Just Added', 'Top Rated'])
  expect(first).toHaveLength(3 + 6 + libraries.length)
  await expect(list.getByRole('checkbox', { checked: true })).toHaveCount(first.length)
  const edges = await list.locator('li').first().evaluate((li) => {
    const box = (q) => li.querySelector(q).getBoundingClientRect()
    return { row: li.getBoundingClientRect().right, tick: box('.kow-check').right, name: box('.ro-name').left, label: box('.ro-pick').height, handle: box('.ro-handle').right, width: box('.ro-handle').width }
  })
  expect(edges.tick).toBeLessThan(edges.name)
  expect(edges.row - edges.handle).toBeLessThan(8)
  expect(Math.min(edges.label, edges.width)).toBeGreaterThanOrEqual(44)
  await evidence(settings, `settings-rows-${size}`, { fullPage: true })

  step('hr-drag: a drag by the handle, with the page scrolling at the edge, moves Extra 12 to the top')
  const handle = (name) => settings.getByRole('button', { name: `Move ${name}`, exact: true })
  const middle = async (l) => { const b = await l.boundingBox(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 } }
  const touch = phone ? await settings.context().newCDPSession(settings) : undefined
  const finger = (type, at) => touch.send('Input.dispatchTouchEvent', { type, touchPoints: at ? [at] : [] })
  const height = settings.viewportSize().height
  if (phone) {
    // A finger on a row, not on its handle, scrolls the page and moves no row.
    await list.locator('li').nth(4).scrollIntoViewIfNeeded()
    const text = await middle(list.locator('.ro-name').nth(4))
    const top = async () => (await list.boundingBox()).y
    const before = await top()
    await touch.send('Input.synthesizeScrollGesture', { ...text, yDistance: -200, gestureSourceType: 'touch', speed: 1500 })
    await expect.poll(top).toBeLessThan(before - 100)
    expect(await names()).toEqual(first)
  }
  await handle('Extra 12').scrollIntoViewIfNeeded()
  await settings.waitForTimeout(400)
  const from = await middle(handle('Extra 12'))
  const drag = phone
    ? { down: () => finger('touchStart', from), to: (y) => finger('touchMove', { x: from.x + 4, y }), up: () => finger('touchEnd') }
    : { down: async () => { await settings.mouse.move(from.x, from.y); await settings.mouse.down() }, to: (y) => settings.mouse.move(from.x + 4, y), up: () => settings.mouse.up() }
  await drag.down()
  const edge = phone ? 20 : 30
  for (let i = 1; i <= 25; i++) { await drag.to(from.y + ((edge - from.y) * i) / 25); await settings.waitForTimeout(16) }
  // The page scrolls until the top of the list is well in view, and stops there.
  await expect.poll(async () => (await list.boundingBox()).y, { timeout: 15_000 }).toBeGreaterThan(140)
  await settings.waitForTimeout(300)
  expect((await list.boundingBox()).y).toBeLessThan(260)
  await evidence(settings, `settings-drag-held-${size}`)
  const top = (await list.boundingBox()).y + 10
  for (let i = 1; i <= 12; i++) { await drag.to(edge + ((top - edge) * i) / 12); await settings.waitForTimeout(16) }
  await settings.waitForTimeout(300)
  await drag.up()
  await expect.poll(names).toEqual(['Extra 12', ...first.filter((n) => n !== 'Extra 12')])
  await settings.waitForTimeout(700)
  await evidence(settings, `settings-dropped-${size}`)
  const last = libraries.find((l) => l.name === 'Extra 12')
  await expect.poll(async () => (await stored()).customOrder?.[0]).toBe(`library:${last.id}`)
  saveJson(`stored-after-drag-${size}`, await stored())

  step('hr-tabs: the open Home in the other tab has the order at once')
  await expect.poll(async () => (await shelves(page))[0]).toBe('Extra 12')
  await ready(page)
  await evidence(page, `home-custom-${size}`)

  step('hr-escape: Escape puts a held row back')
  if (!phone) {
    const at = await middle(handle('Extra 12'))
    await settings.mouse.move(at.x, at.y); await settings.mouse.down()
    await settings.mouse.move(at.x, at.y + 200, { steps: 10 })
    await settings.keyboard.press('Escape')
    await settings.mouse.up()
    expect((await names())[0]).toBe('Extra 12')
  }

  step('hr-keys: ten fast key moves are all stored, in order, and the focus stays on the row')
  await handle('Extra 12').focus()
  for (let i = 0; i < 10; i++) await settings.keyboard.press('ArrowDown')
  for (let i = 0; i < 7; i++) await settings.keyboard.press('ArrowUp')
  await expect(handle('Extra 12')).toBeFocused()
  const moved = await names()
  expect(moved.indexOf('Extra 12')).toBe(3)
  await expect.poll(async () => (await stored()).customOrder.filter((id) => id !== `library:${last.id}`).length).toBe(moved.length - 1)
  await expect.poll(async () => (await stored()).customOrder.indexOf(`library:${last.id}`)).toBe(3)
  for (let i = 0; i < 3; i++) await settings.keyboard.press('ArrowUp')
  await expect.poll(async () => (await stored()).customOrder.indexOf(`library:${last.id}`)).toBe(0)
  await expect(settings.locator('.ro-said')).toHaveText('Extra 12: place 1 of 23.')

  step('hr-refused: a save that fails is taken back and says so')
  // In every tab: each open tab saves a change, so one that got through would keep it.
  await page.context().route('**/me/preferences/home', (r) => (r.request().method() === 'PUT' ? r.fulfill({ status: 500, body: '{}' }) : r.continue()))
  await handle('Extra 12').focus()
  await settings.keyboard.press('ArrowDown')
  await expect(settings.locator('[data-setting="home-rows"]').getByRole('alert')).toBeVisible()
  await expect.poll(async () => (await names())[0]).toBe('Extra 12')
  await settings.waitForTimeout(700)
  await evidence(settings, `settings-refused-${size}`)
  expect((await names())[0]).toBe('Extra 12')
  await page.context().unroute('**/me/preferences/home')

  step('hr-paint: a reload paints the custom order at once, also before moss answers')
  await page.addInitScript(watchFrames)
  await page.reload()
  await expect(banner(page)).toBeVisible()
  await ready(page)
  const reload = await frames(page)
  saveJson(`frames-reload-${size}`, reload)
  expect(reload.filter((f) => f.names.length > 0 && f.names[0] !== 'Extra 12')).toEqual([])

  step('hr-continue-off: Home has no Continue Watching row, the list keeps its place, and the banner still shows the title to resume')
  const before = await names()
  const order = (await stored()).customOrder
  await tick('Continue Watching').click()
  await expect.poll(() => shelves(page)).not.toContain('Continue Watching')
  expect(await names()).toEqual(before)
  await expect.poll(stored).toEqual({ version: 1, customOrder: order, shownRows: { 'row:continue': false } })
  await expect(page.getByRole('region', { name: /^Resume / })).toBeVisible()
  await evidence(page, `home-continue-off-${size}`)

  step('hr-hero-off: no banner, on the open Home at once, and none in any frame of a reload')
  await settings.getByRole('switch', { name: 'Hero Banner' }).click()
  await expect(page.locator('.hero')).toHaveCount(0)
  await expect.poll(async () => (await stored()).heroBanner).toBe(false)
  await settings.waitForTimeout(900)
  await evidence(settings, `settings-hero-off-${size}`, { fullPage: true })
  requests.length = 0
  await page.reload()
  await ready(page)
  await page.waitForTimeout(4000) // the pictures of the other banner pages load after a pause
  const bare = await frames(page)
  saveJson(`frames-hero-off-${size}`, bare)
  expect(bare.some((f) => f.hero)).toBe(false)
  expect(requests.filter((r) => /continue-watching|\/movies\/|\/series\//.test(r))).toEqual([])
  saveJson(`requests-hero-off-${size}`, requests)
  await evidence(page, `home-hero-off-${size}`)

  step('hr-all-off: with every row off too, Home says so and leads to the list, and Reset brings every row back')
  // By place: several rows can have the same name.
  for (const row of await list.locator('li').all()) if (await row.getByRole('checkbox').isChecked()) await row.locator('.ro-pick').click()
  await expect(list.getByRole('checkbox', { checked: true })).toHaveCount(0)
  await expect(page.getByRole('heading', { name: 'Every Row Is Off' })).toBeVisible()
  await expect(page.locator('.hm-main h2')).toHaveCount(0)
  await evidence(page, `home-all-off-${size}`)
  await evidence(settings, `settings-all-off-${size}`, { fullPage: true })
  await expect(page.getByRole('link', { name: 'Choose Rows' })).toHaveAttribute('href', /preferences\/layout\?tab=home/)
  await settings.getByRole('switch', { name: 'Hero Banner' }).click()
  await expect(banner(page)).toBeVisible()
  await ready(page)
  await evidence(page, `home-banner-alone-${size}`)
  await settings.getByRole('button', { name: 'Reset', exact: true }).click()
  await expect.poll(stored).toEqual({ version: 1, heroBanner: true, customOrder: [], shownRows: {} })
  await expect.poll(async () => (await shelves(page)).slice(0, 2)).toEqual(['Continue Watching', 'Just Added'])

  step('hr-matrix: the banner, Continue Watching and the order, together, at three widths')
  const mine = [`library:${films.id}`, 'row:top_rated', 'row:just_added', 'row:continue']
  const views = phone ? [['390', { phone: true }]] : [['1400', { viewport: { width: 1400, height: 900 } }], ['3440', { viewport: { width: 3440, height: 1440 } }]]
  for (const [label, view] of views) {
    for (const heroBanner of [true, false]) for (const continueOn of [true, false]) for (const order of ['default', 'custom']) {
      await viewer.put('/api/v1/me/preferences/home', { value: { version: 1, heroBanner, customOrder: order === 'custom' ? mine : [], shownRows: { 'row:continue': continueOn } } })
      const p = await open('viewer', view)
      await quiet(p)
      await p.addInitScript(watchFrames)
      await p.goto(app('/'))
      await expect.poll(async () => (await shelves(p))[0]).toBe(order === 'custom' ? 'Films' : continueOn ? 'Continue Watching' : 'Just Added')
      await ready(p)
      const name = `matrix-${label}-hero-${heroBanner ? 'on' : 'off'}-continue-${continueOn ? 'on' : 'off'}-${order}`
      await evidence(p, name)
      // A new sign-in on a browser that knows nothing: no banner and no row that is off, in any frame.
      const seen = await frames(p)
      if (!heroBanner) expect(seen.some((f) => f.hero)).toBe(false)
      if (!continueOn) expect(seen.some((f) => f.names.includes('Continue Watching'))).toBe(false)
      const m = await p.evaluate(() => {
        const box = (q) => { const b = document.querySelector(q)?.getBoundingClientRect(); return b && { top: Math.round(b.top), bottom: Math.round(b.bottom) } }
        return { bar: box('.hm-bar') ?? box('.phone-bar, .pb'), hero: box('.hm-main .hero'), first: box('.hm-main .hm-shelf h2') && { top: box('.hm-main .hm-shelf h2').top, bottom: box('.hm-main .hm-shelf').bottom }, width: document.documentElement.scrollWidth, window: innerWidth, height: innerHeight }
      })
      saveJson(name, { ...m, frames: seen })
      expect(m.width).toBe(m.window)
      if (!phone && heroBanner) { expect(m.first.top).toBeLessThan(m.hero.bottom); expect(m.first.bottom).toBeLessThanOrEqual(m.height) }
      if (!heroBanner) { expect(m.first.top).toBeGreaterThan(phone ? 52 : m.bar.bottom); expect(m.first.top).toBeLessThan(140) }
      await p.context().close()
    }
  }

  step('hr-requests: a custom order adds at most one request at the start')
  const counts = {}
  for (const order of ['default', 'custom']) {
    await viewer.put('/api/v1/me/preferences/home', { value: { version: 1, customOrder: order === 'custom' ? [...libraries.slice(-4).map((l) => `library:${l.id}`), 'row:continue'] : [] } })
    const p = await open('viewer', phone ? { phone: true } : { viewport: { width: 1400, height: 900 } })
    const calls = []
    p.on('request', (r) => { if (/\/api\/v1\/(rows|libraries\/|continue)/.test(r.url())) calls.push(r.url().replace(/^.*\/api\/v1/, '')) })
    await p.goto(app('/'))
    await expect(banner(p)).toBeVisible()
    await ready(p)
    counts[order] = calls
    await p.context().close()
  }
  saveJson(`requests-${size}`, counts)
  step(`requests at the start: default ${counts.default.length}, custom ${counts.custom.length}`)
  expect(counts.custom.length).toBeLessThanOrEqual(counts.default.length + 1)

  step('hr-slow: on a new browser with a slow moss, Home shows rows with no names after 300 ms, and a fast answer shows none')
  await viewer.put('/api/v1/me/preferences/home', { value: { version: 1, heroBanner: false, shownRows: { 'row:continue': false } } })
  for (const wait of [2500, 0]) {
    const p = await open('viewer', phone ? { phone: true } : { viewport: { width: 1400, height: 900 } })
    await quiet(p)
    await p.route('**/me/preferences/**', async (r) => { if (wait && r.request().method() === 'GET') await new Promise((done) => { setTimeout(done, wait) }); await r.continue() })
    await p.addInitScript(() => {
      const seen = (window.__waits = [])
      const look = () => {
        const main = document.querySelector('.hm-main')
        const now = main && JSON.stringify({ waits: main.getAttribute('aria-busy') === 'true', blocks: main.querySelectorAll(':scope > .hm-shelf .hm-row--sk').length, hero: !!main.querySelector('.hero'), names: [...main.querySelectorAll('h2')].map((h) => h.textContent).filter(Boolean).slice(0, 3) })
        if (now && !seen.some((s) => s.now === now)) seen.push({ at: Math.round(performance.now()), now })
        requestAnimationFrame(look)
      }
      requestAnimationFrame(look)
    })
    await p.goto(app('/'))
    if (wait) { await expect(p.locator('.hm-main[aria-busy] .hm-row--sk').first()).toBeVisible(); await p.waitForTimeout(300); await evidence(p, `home-slow-${size}`) }
    await expect.poll(async () => (await shelves(p))[0]).toBe('Just Added')
    await ready(p)
    const seen = (await p.evaluate(() => window.__waits)).map(({ at, now }) => ({ at, ...JSON.parse(now) }))
    saveJson(`waits-${wait ? 'slow' : 'fast'}-${size}`, seen)
    expect(seen.some((f) => f.hero || f.names.includes('Continue Watching'))).toBe(false)
    const waiting = seen.filter((f) => f.waits)
    expect(waiting.flatMap((f) => f.names)).toEqual([])
    expect(waiting.some((f) => f.blocks > 0)).toBe(wait > 0)
    if (wait) expect(waiting.find((f) => f.blocks > 0).at - waiting[0].at).toBeGreaterThan(250)
    await p.context().close()
  }

  step('hr-user: another user on the same browser has their own Home, and never a name of this one')
  await viewer.put('/api/v1/me/preferences/home', { value: { version: 1, heroBanner: false, customOrder: [...libraries.map((l) => `library:${l.id}`), 'row:continue'] } })
  await page.reload()
  await expect.poll(async () => (await shelves(page))[0]).toBe(libraries[0].name)
  await page.context().request.post(`${state.appUrl}/api/v1/auth/logout`)
  const signIn = await page.context().request.post(`${state.appUrl}/api/v1/auth/login`, { data: other })
  expect(signIn.ok()).toBe(true)
  // An earlier drive of this launch can have left their choices in moss.
  expect((await page.context().request.put(`${state.appUrl}/api/v1/me/preferences/home`, { data: { value: { version: 1 } } })).ok()).toBe(true)
  await page.reload()
  await expect.poll(() => shelves(page)).toContain('Films')
  await ready(page)
  const theirs = await frames(page)
  saveJson(`frames-other-user-${size}`, theirs)
  expect(theirs.some((f) => f.names.some((n) => n.startsWith('Extra')))).toBe(false)
  await expect(banner(page)).toBeVisible()
  await evidence(page, `home-other-user-${size}`)

  step('hr-empty: a user with no library has the empty Home, with and without the banner')
  const users = (await admin.get('/api/v1/admin/users')).items
  const second = users.find((u) => u.username === other.username)
  await admin.put(`/api/v1/admin/users/${second.id}/libraries`, { library_ids: [] })
  await page.reload()
  await expect(page.getByRole('heading', { name: 'Nothing to watch yet' })).toBeVisible()
  await expect(page.locator('.hero')).toHaveCount(0)
  await evidence(page, `home-empty-${size}`)
  await settings.reload()
  await expect(settings.getByRole('switch', { name: 'Hero Banner' })).toBeEnabled()
  await settings.getByRole('switch', { name: 'Hero Banner' }).click()
  await expect(list.locator('li')).toHaveCount(3)
  await evidence(settings, `settings-no-library-${size}`, { fullPage: true })
  await page.reload()
  await expect(page.getByRole('heading', { name: 'Nothing to watch yet' })).toBeVisible()
  await evidence(page, `home-empty-hero-off-${size}`)
  await viewer.put('/api/v1/me/preferences/home', { value: { version: 1 } })
}
