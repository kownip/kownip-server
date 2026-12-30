// The phone layout at 390 px (touch emulated): the top bar, the tab bar, More, Watch Party, the Home hero and rows, the
// Library tab, a show's page with its episode sheet, the player's tap, and the admin portal's tab bar and More.
import { expect, test } from './fixtures'
import { appUrl, leaveCurrentRoom, waitForPlayer } from './support/watchParty'
import { ADMIN, servers } from './support/env'
import type { Browser, Locator, Page } from '@playwright/test'

/** A 390 px touch phone signed in as the admin, who can see every library (a test user sees only the movie's). */
async function adminPhone(browser: Browser): Promise<Page> {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })
  const res = await context.request.post(`${servers().appUrl}/api/v1/auth/login`, { data: ADMIN })
  expect(res.ok(), 'admin sign-in').toBeTruthy()
  const page = await context.newPage()
  await leaveCurrentRoom(page)
  return page
}

/** One finger from (x0, y0) to (x1, y1), as touch events (Chromium). */
async function swipe(page: Page, x0: number, y0: number, x1: number, y1: number) {
  const cdp = await page.context().newCDPSession(page)
  const point = (x: number, y: number) => [{ x, y, id: 1 }]
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: point(x0, y0) })
  for (let i = 1; i <= 8; i++) {
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: point(x0 + ((x1 - x0) * i) / 8, y0 + ((y1 - y0) * i) / 8) })
    await page.waitForTimeout(16)
  }
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
}

async function swipeDown(page: Page, on: Locator) {
  const box = (await on.boundingBox())!
  await swipe(page, box.x + box.width / 2, box.y + 10, box.x + box.width / 2, box.y + 10 + 500)
}

const noSideways = async (page: Page) => {
  const o = await page.evaluate(() => ({ scroll: document.documentElement.scrollWidth, width: innerWidth }))
  expect(o.scroll, 'the page is wider than the screen').toBeLessThanOrEqual(o.width)
}

const fontPx = (field: Locator) => field.evaluate((el) => parseFloat(getComputedStyle(el).fontSize))

test('390 px: the tab bar goes to Library and More, and the top bar search opens, clears and closes', async ({ peer }) => {
  const { page } = await peer({ phone: true })
  await page.goto(appUrl('/'))
  const tabs = page.getByRole('navigation', { name: 'Main' })
  await expect(tabs.getByRole('link', { name: 'Home' })).toHaveAttribute('aria-current', 'page')
  await noSideways(page)

  await tabs.getByRole('link', { name: 'Library' }).tap()
  await expect(page).toHaveURL(/#\/library$/)
  await expect(tabs.getByRole('link', { name: 'Library' })).toHaveAttribute('aria-current', 'page')
  await noSideways(page)

  await tabs.getByRole('link', { name: 'More' }).tap()
  await expect(page).toHaveURL(/#\/more$/)
  await expect(page.getByRole('heading', { name: 'More' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Sign out' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'System' })).toHaveCount(0) // not an admin
  await noSideways(page)

  const bar = page.getByRole('banner')
  await bar.getByRole('button', { name: 'Search' }).tap()
  await expect(page).toHaveURL(/#\/search$/)
  const field = bar.getByRole('searchbox', { name: 'Search' })
  await expect(field).toBeFocused()
  expect(await fontPx(field), 'iOS zooms into a field under 16px').toBeGreaterThanOrEqual(16)
  await expect(page.locator('.sr-field')).toBeHidden() // one field on the Search page
  await field.fill('farm')
  await field.press('Enter')
  await expect(page).toHaveURL(/#\/search\?q=farm$/)
  await field.tap()
  await bar.getByRole('button', { name: 'Clear search' }).tap()
  await expect(field).toHaveValue('')
  await expect(field).toBeFocused()
  await bar.getByRole('button', { name: 'Close search' }).tap()
  await expect(page).toHaveURL(/#\/more$/)
  await expect(bar.getByRole('link', { name: 'kownip home' })).toBeVisible()
  // A tap outside the empty field is a cancel too.
  await bar.getByRole('button', { name: 'Search' }).tap()
  await expect(page).toHaveURL(/#\/search$/)
  await page.locator('main').tap({ position: { x: 20, y: 300 } })
  await expect(page).toHaveURL(/#\/more$/)
})

test('390 px: Sign out on More returns to the sign-in page', async ({ peer }) => {
  const { page } = await peer({ phone: true })
  await page.goto(appUrl('/more'))
  await page.getByRole('button', { name: 'Sign out' }).tap()
  await expect(page.getByRole('heading', { name: /^Sign in/ })).toBeVisible()
})

test('390 px: the Watch Party drawer closes by its X and by a swipe; a member is back in their room by itself after a reload', async ({ peer }) => {
  const { page, context } = await peer({ phone: true })
  await page.goto(appUrl('/'))
  const button = page.getByRole('banner').getByRole('button', { name: 'Watch Party', exact: true })
  await expect(button).toBeVisible()

  await button.tap()
  const sheet = page.getByRole('dialog', { name: 'Watch Party' })
  await expect(sheet).toBeVisible()
  await page.waitForTimeout(600) // the sheet has slid in
  const close = sheet.locator('.drawer-head').getByRole('button', { name: 'Close' })
  const first = sheet.locator('.drawer-body > *').first()
  const [x, c] = [(await close.boundingBox())!, (await first.boundingBox())!]
  expect(x.y + x.height, 'the X sits above the content').toBeLessThanOrEqual(c.y + 1)
  const code = sheet.getByRole('textbox', { name: 'Join with a code' })
  expect(await fontPx(code)).toBeGreaterThanOrEqual(16)
  await expect(sheet.getByRole('button', { name: 'Resume', exact: true })).toHaveCount(0)
  await close.tap()
  await expect(sheet).toHaveCount(0)
  await button.tap()
  await expect(sheet).toBeVisible()
  await page.waitForTimeout(600)
  await swipeDown(page, sheet.locator('.drawer-grab'))
  await expect(sheet).toHaveCount(0)

  // A room this person is in (made elsewhere): after a reload the page is in it by itself, with no Resume step.
  const made = await context.request.post(`${servers().appUrl}/api/v1/watch-party/rooms`, { data: { name: 'Phone room' } })
  expect(made.ok()).toBeTruthy()
  await page.reload()
  await expect(page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'More, in a Watch Party room' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Resume', exact: true })).toHaveCount(0)

  await page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: /^More/ }).tap()
  await page.getByRole('main').getByRole('button', { name: 'Watch Party', exact: true }).tap()
  await expect(page).toHaveURL(/#\/watch-party$/)
  await expect(page.getByRole('heading', { name: 'Phone room', level: 1 })).toBeVisible()
  await expect(page.getByRole('region', { name: 'Now playing' })).toBeVisible()
  await expect(page.getByRole('list', { name: 'Members' }).locator('.wp-member')).toHaveCount(1)
  await expect(page.getByRole('button', { name: 'End room' })).toBeVisible()
  await noSideways(page)
  await page.screenshot({ path: '/tmp/kow-phone-shots/watch-party-page-in-room-host-390.png' })
  // The drawer in the room: the room's name in the header, Settings on its right.
  await page.getByRole('banner').getByRole('button', { name: /^Watch Party, / }).tap()
  const inRoom = page.getByRole('dialog', { name: 'Phone room' })
  await expect(inRoom.locator('.drawer-head').getByRole('button', { name: 'Settings' })).toBeVisible()
  await page.waitForTimeout(600)
  await page.screenshot({ path: '/tmp/kow-phone-shots/watch-party-drawer-in-room-390.png' })
  // Home with the pill in a room.
  await inRoom.locator('.drawer-head').getByRole('button', { name: 'Close' }).tap()
  await page.goto(appUrl('/'))
  await page.waitForTimeout(1500)
  await page.screenshot({ path: '/tmp/kow-phone-shots/home-in-room-pill-390.png' })
})

test('390 px: the hero swipes to the next page, a row swipe is not a tap, and a poster tap opens its title', async ({ browser }) => {
  const page = await adminPhone(browser)
  await page.goto(appUrl('/'))
  const hero = page.locator('.hm-main > .hero')
  await expect(hero.locator('.hm-pages')).toBeVisible()
  await expect(hero.locator('.hero-next:visible')).toHaveCount(0)
  const first = await hero.getAttribute('aria-label')
  const box = (await hero.boundingBox())!
  await swipe(page, box.width * 0.85, box.y + box.height * 0.35, box.width * 0.15, box.y + box.height * 0.35)
  await expect.poll(() => hero.getAttribute('aria-label')).not.toBe(first)
  await noSideways(page)

  const row = page.locator('.hm-shelf .hm-row').nth(1)
  await row.scrollIntoViewIfNeeded()
  const rowBox = (await row.boundingBox())!
  await swipe(page, rowBox.x + rowBox.width * 0.8, rowBox.y + rowBox.height * 0.4, rowBox.x + rowBox.width * 0.2, rowBox.y + rowBox.height * 0.4)
  await page.waitForTimeout(400)
  await expect(page).toHaveURL(/#\/$/)

  await row.locator('.hm-open').first().tap()
  await expect(page).toHaveURL(/#\/title\//)
  await page.context().close()
})

test('390 px: Library tab → a library → a poster opens its title', async ({ browser }) => {
  const page = await adminPhone(browser)
  await page.goto(appUrl('/'))
  await page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'Library' }).tap()
  const rows = page.locator('.plb-row')
  await expect(rows.first()).toBeVisible()
  await expect(page.locator('.lb-preview, .lb-lead')).toHaveCount(0) // no intro, no preview shelves
  await rows.first().tap()
  await expect(page).toHaveURL(/#\/library\/[^/]+$/)
  await expect(page.getByRole('banner').getByRole('button', { name: 'Back' })).toBeVisible()
  await expect(page.locator('.lp-grid .lp-card').first()).toBeVisible()
  await noSideways(page)
  await page.locator('.lp-grid .lp-card').first().tap()
  await expect(page).toHaveURL(/#\/title\//)
  await page.context().close()
})

/** A series the admin can see with two seasons or more, found through the API. */
async function twoSeasonShow(page: Page): Promise<string> {
  const api = page.context().request
  const libs = (await (await api.get(`${servers().appUrl}/api/v1/libraries`)).json()) as { items: { id: string }[] }
  for (const lib of libs.items) {
    const titles = (await (await api.get(`${servers().appUrl}/api/v1/libraries/${lib.id}/titles`, { params: { limit: 50 } })).json()) as { items?: { kind: string; id: string }[] }
    for (const t of titles.items ?? []) {
      if (t.kind !== 'series') continue
      const s = (await (await api.get(`${servers().appUrl}/api/v1/series/${t.id}`)).json()) as { seasons?: { number: number }[] }
      if ((s.seasons ?? []).filter((x) => x.number > 0).length >= 2) return t.id
    }
  }
  throw new Error('The data has no series with two seasons.')
}

test('390 px: a show is one page; a season swaps the episodes; the episode sheet is tall, swipes away, and plays; a tap on the picture only toggles the controls', async ({ browser }) => {
  const page = await adminPhone(browser)
  const id = await twoSeasonShow(page)
  await page.goto(appUrl(`/title/${id}`))
  await expect(page.locator('.td-ph')).toBeVisible()
  await expect(page.locator('.td .hero')).toHaveCount(0)
  // A title is a sheet at phone width: a round X at its top left, no top bar.
  const titleSheet = page.locator('.td-sheet-page')
  await expect(titleSheet.locator('.drawer-head--float').getByRole('button', { name: 'Close' })).toBeVisible()
  const list = page.getByRole('region', { name: 'Episodes' })
  await expect(list.locator('.td-chip').first()).toBeVisible()
  await expect(list.locator('.td-pep').first()).toBeVisible()
  await noSideways(page)

  const before = await list.locator('.td-pep b').first().textContent()
  const otherName = (await list.locator('.td-chip[aria-pressed="false"]').first().textContent())!
  const other = list.getByRole('button', { name: otherName, exact: true })
  await other.tap()
  await expect(other).toHaveAttribute('aria-pressed', 'true')
  await expect.poll(() => list.locator('.td-pep b').first().textContent()).not.toBe(before)

  const row = list.locator('.td-pep:not(.is-missing)').first()
  const name = (await row.locator('b').textContent())!
  const openSheet = async () => {
    await row.locator('button').tap()
    const sheet = page.locator('.td-sheet')
    await expect(sheet.locator('.td-sheet-title')).toHaveText(name)
    await page.waitForTimeout(600) // the sheet has slid in
    return sheet
  }
  const scroller = titleSheet.locator('.drawer-body')
  await scroller.evaluate((el) => el.scrollTo(0, 120))
  const scrollBefore = await scroller.evaluate((el) => el.scrollTop)
  let sheet = await openSheet()
  // The page behind the sheet does not scroll: not by a swipe on the backdrop, nor by one on the sheet.
  await swipe(page, 195, 20, 195, 10)
  await swipe(page, 195, 600, 195, 300)
  await expect(sheet).toBeVisible()
  const top = (await sheet.boundingBox())!.y
  expect(top, 'the sheet opens just under the top').toBeLessThanOrEqual(16 + 12)
  const x = (await sheet.locator('.drawer-head').getByRole('button', { name: 'Close' }).boundingBox())!
  const still = (await sheet.locator('.td-sheet-still').boundingBox())!
  expect(x.y + x.height, 'the X sits above the still').toBeLessThanOrEqual(still.y + 1)
  await swipeDown(page, sheet.locator('.drawer-head'))
  await expect(sheet).toHaveCount(0)
  expect(await scroller.evaluate((el) => el.scrollTop), 'the title sheet is where it was').toBe(scrollBefore)

  sheet = await openSheet()
  await sheet.getByRole('button', { name: /^(Play|Resume · .*)$/ }).tap()
  await expect(sheet).toHaveCount(0)
  const player = page.locator('.pl[data-mode="full"]')
  await expect(player).toBeVisible({ timeout: 20_000 })

  // The tap: it shows the controls and the picture keeps playing; a second tap hides them.
  const video = player.locator('video')
  await expect.poll(() => video.evaluate((v: HTMLVideoElement) => !v.paused && v.currentTime > 0.5), { timeout: 30_000 }).toBe(true)
  await expect(player).not.toHaveAttribute('data-up', { timeout: 10_000 })
  await video.tap()
  await expect(player).toHaveAttribute('data-up')
  const t0 = await video.evaluate((v: HTMLVideoElement) => v.currentTime)
  await page.waitForTimeout(1200)
  expect(await video.evaluate((v: HTMLVideoElement) => v.paused)).toBe(false)
  expect(await video.evaluate((v: HTMLVideoElement) => v.currentTime)).toBeGreaterThan(t0)
  await video.tap()
  await expect(player).not.toHaveAttribute('data-up')
  await page.context().close()
})

test('390 px: admin has the shared top bar (Downloads on the right), Dashboard and More tabs, and a middle tab for a page opened from More', async ({ browser }) => {
  const page = await adminPhone(browser)
  await page.goto(appUrl('/admin/dashboard'))
  const nav = page.getByRole('navigation', { name: 'Main' })
  await expect(nav.locator('.side-rail-list > li:visible > a')).toHaveText(['Dashboard', 'More'], { useInnerText: true })
  const bar = page.locator('header.ph-bar')
  await expect(bar.getByRole('button', { name: 'Downloads' })).toBeVisible()
  await expect(bar.getByRole('button', { name: /^Watch Party/ })).toHaveCount(0)
  await bar.getByRole('button', { name: 'Downloads' }).tap()
  const sheet = page.getByRole('dialog', { name: 'Downloads' })
  await expect(sheet).toBeVisible()
  await sheet.getByRole('button', { name: 'Close' }).tap()
  await expect(sheet).toHaveCount(0)
  await nav.getByRole('link', { name: 'More' }).tap()
  await expect(page.getByRole('heading', { name: 'More' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Sign out' })).toBeVisible()
  await page.getByRole('button', { name: 'Users' }).tap()
  await expect(page).toHaveURL(/#\/admin\/users$/)
  // The page opened from More is now the middle tab, current; Dashboard keeps it.
  await expect(nav.locator('.side-rail-list > li:visible > a')).toHaveText(['Dashboard', 'Users', 'More'], { useInnerText: true })
  await expect(nav.getByRole('link', { name: 'Users' })).toHaveAttribute('aria-current', 'page')
  await nav.getByRole('link', { name: 'Dashboard' }).tap()
  await expect(page).toHaveURL(/#\/admin\/dashboard$/)
  await expect(nav.locator('.side-rail-list > li:visible > a')).toHaveText(['Dashboard', 'Users', 'More'], { useInnerText: true })
  await bar.getByRole('link', { name: 'kownip home' }).tap()
  await expect(page).toHaveURL(/#\/$/)
  await page.context().close()
})

test('800 px: the admin rail is as on main (Dashboard, Library, Requests, Download, More); a page from More adds no tab', async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 800, height: 900 }, hasTouch: true })
  expect((await context.request.post(`${servers().appUrl}/api/v1/auth/login`, { data: ADMIN })).ok(), 'admin sign-in').toBeTruthy()
  const page = await context.newPage()
  await page.goto(appUrl('/admin/dashboard'))
  const nav = page.getByRole('navigation', { name: 'Main' })
  const main = ['Dashboard', 'Library', 'Requests', 'Download', 'More']
  await expect(nav.locator('.side-rail-list > li:visible > a')).toHaveText(main, { useInnerText: true })
  await expect(page.locator('header.ph-bar')).toHaveCount(0)
  await expect(page.locator('header.topbar')).toBeVisible()
  await nav.getByRole('link', { name: 'More' }).tap()
  await page.getByRole('button', { name: 'Jobs' }).tap()
  await expect(page).toHaveURL(/#\/admin\/jobs$/)
  await expect(nav.locator('.side-rail-list > li:visible > a')).toHaveText(main, { useInnerText: true })
  await expect(nav.getByRole('link', { name: 'More' })).toHaveAttribute('aria-current', 'page')
  await context.close()
})

test('390 px: on admin pages with settings, the settings button is on the title row at the far right of the content', async ({ browser }) => {
  const page = await adminPhone(browser)
  for (const [path, name] of [['/admin/download', 'Download settings'], ['/admin/requests', 'Requests settings'], ['/admin/library', 'Library settings'], ['/admin/releases', 'Releases settings']] as const) {
    await page.goto(appUrl(path))
    const gear = page.getByRole('button', { name, exact: true })
    await expect(gear).toBeVisible()
    const g = (await gear.boundingBox())!
    const title = (await page.locator('.kow-page-title h1').first().boundingBox())!
    const content = (await page.locator('.list-page').first().boundingBox())!
    expect(g.y < title.y + title.height && g.y + g.height > title.y, `${path}: the button is on the title's line`).toBe(true)
    expect(Math.abs(g.x + g.width - (content.x + content.width)), `${path}: the button ends at the content's right edge`).toBeLessThanOrEqual(2)
    await noSideways(page)
  }
  await page.context().close()
})

test('390 px: after a change on admin Settings, "Saved" is inside the setting card, on its title row', async ({ browser }) => {
  const page = await adminPhone(browser)
  await page.goto(appUrl('/admin/settings'))
  const row = page.locator('.kow-set-row').filter({ has: page.locator('input.kow-input[type="text"]:enabled, input.kow-input:not([type]):enabled') }).first()
  await expect(row).toBeVisible()
  const field = row.locator('input.kow-input').first()
  const before = await field.inputValue()
  await field.fill(`${before} e2e`)
  await field.press('Enter')
  const stamp = row.locator('.kow-set-stamp')
  await expect(stamp).toHaveText('Saved')
  const [s, r, n] = [(await stamp.boundingBox())!, (await row.boundingBox())!, (await row.locator('.kow-set-name').boundingBox())!]
  expect(s.y >= r.y && s.y + s.height <= r.y + r.height && s.x + s.width <= r.x + r.width, 'inside the card').toBe(true)
  expect(s.y < n.y + n.height && s.y + s.height > n.y, 'on the title row').toBe(true)
  await page.screenshot({ path: '/tmp/kow-phone-shots/admin-settings-saved-390.png' })
  await field.fill(before)
  await field.press('Enter')
  await page.context().close()
})

test('390 px: no admin page has more than one settings control in its header', async ({ browser }) => {
  const page = await adminPhone(browser)
  const pages = ['dashboard', 'library', 'requests', 'releases', 'download', 'users', 'apps', 'playback', 'settings', 'jobs', 'issues', 'logs', 'developer']
  for (const p of pages) {
    await page.goto(appUrl(`/admin/${p}`))
    await page.locator('.kow-page-title').first().waitFor()
    const names = await page.locator('.kow-page-title').first().locator('button, a').evaluateAll((els) => els.filter((e) => (e as HTMLElement).offsetParent !== null).map((e) => e.getAttribute('aria-label') ?? e.textContent ?? ''))
    expect(names.filter((n) => /settings$/i.test(n.trim())).length, `${p}: ${names.join(', ')}`).toBeLessThanOrEqual(1)
  }
  await page.context().close()
})

test('390 px: admin Library rows are compact and open their details in a sheet; an empty page centres its message', async ({ browser }) => {
  const page = await adminPhone(browser)
  await page.goto(appUrl('/admin/library'))
  const row = page.locator('.library-card-toggle').first()
  await expect(row).toBeVisible()
  expect((await row.boundingBox())!.height, 'a row is at most 64px').toBeLessThanOrEqual(64)
  await expect(page.locator('.library-card-path:visible')).toHaveCount(0)
  await row.tap()
  await expect(page.locator('.library-sheet')).toBeVisible()
  await page.keyboard.press('Escape')
  const tools = await page.locator('.kow-page-title, .toolbar-tools').first().locator('button:visible').count()
  expect(tools).toBeLessThanOrEqual(4)

  await page.goto(appUrl('/admin/requests'))
  const empty = page.locator('.acq-empty, .live-none, p.empty').first()
  if (await empty.count()) {
    const e = (await empty.boundingBox())!
    const header = (await page.locator('header.ph-bar').boundingBox())!
    const tabs = (await page.locator('.side-rail').boundingBox())!
    const mid = (header.y + header.height + tabs.y) / 2
    expect(Math.abs(e.y + e.height / 2 - mid), 'the message is near the middle of the free screen').toBeLessThanOrEqual((tabs.y - header.y - header.height) * 0.1)
    expect(await page.evaluate(() => document.querySelector('.canvas')!.scrollHeight <= document.querySelector('.canvas')!.clientHeight + 1)).toBe(true)
  }
  await page.context().close()
})

test('390 px: the Watch Party panel in the player is the shared bottom drawer, over the player', async ({ peer, movie }) => {
  const { page, context } = await peer({ phone: true })
  const made = await context.request.post(`${servers().appUrl}/api/v1/watch-party/rooms`, { data: { name: 'Player room' } })
  expect(made.ok()).toBeTruthy()
  await page.goto(appUrl(`/title/${movie.id}`))
  await expect(page.getByRole('banner').getByRole('button', { name: /^Watch Party, 1 member/ })).toBeVisible()
  await page.locator('.td-sheet-page').getByRole('button', { name: /^Play/ }).first().tap() // the title is a sheet over Home
  await waitForPlayer(page)
  await expect(page.locator('.pl[data-mode="full"]')).toBeVisible()
  // A tap on the picture brings the controls up; then the Watch Party button.
  const watchParty = page.locator('.pl .wp-btn--player')
  await expect.poll(async () => {
    if (await page.locator('.pl[data-up]').count() === 0) await page.locator('.pl-video').tap()
    return page.locator('.pl[data-up]').count()
  }).toBe(1)
  await watchParty.tap()
  const sheet = page.getByRole('dialog', { name: 'Player room' })
  await expect(sheet).toBeVisible()
  await expect(sheet.locator('.drawer.drawer-bottom')).toHaveCount(1)
  await expect(sheet.locator('.drawer-head').getByRole('button', { name: 'Close' })).toBeVisible()
  await expect(sheet.locator('.drawer-head').getByRole('button', { name: 'Settings' })).toBeVisible()
  await expect(page.locator('.pl .wp-pop')).toHaveCount(0) // not the floating box
  await page.waitForTimeout(600)
  const hit = await page.evaluate(() => { const d = document.querySelector('.drawer-bottom')!.getBoundingClientRect(); return document.elementFromPoint(d.x + d.width / 2, d.y + 40)?.closest('.drawer-bottom') !== null })
  expect(hit, 'the drawer is over the player').toBe(true)
  await page.screenshot({ path: '/tmp/kow-phone-shots/player-watch-party-drawer-390.png' })
  await sheet.locator('.drawer-head').getByRole('button', { name: 'Close' }).tap()
  await expect(sheet).toHaveCount(0)
})

test('390 px: the hero is one track: during a drag both pages show their buttons, the snap removes none, and the clear art fits its box', async ({ browser }) => {
  const page = await adminPhone(browser)
  await page.goto(appUrl('/'))
  const hero = page.locator('.hm-main > .hero')
  const current = hero.locator('.ph-page[data-current]')
  await expect(current.locator('[data-hero-play], [data-hero-details]').first()).toBeVisible()
  await page.waitForTimeout(1500) // the neighbours' details arrive
  await page.screenshot({ path: '/tmp/kow-phone-shots/hero-tall-390.png' })
  // Mark the next page's node, and watch for any removed button.
  await page.evaluate(() => {
    const next = document.querySelector('.ph-page[data-current] + .ph-page') as HTMLElement
    next.dataset.mark = 'next'
    const w = window as unknown as { removedButtons: number }
    w.removedButtons = 0
    new MutationObserver((list) => {
      for (const m of list) for (const n of Array.from(m.removedNodes)) if (n instanceof Element && (n.matches('button') || n.querySelector('button'))) w.removedButtons++
    }).observe(document.querySelector('.ph-track')!, { childList: true, subtree: true })
  })
  const box = (await hero.boundingBox())!
  const cdp = await page.context().newCDPSession(page)
  const y = box.y + box.height * 0.3
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: box.width * 0.85, y, id: 1 }] })
  for (let i = 1; i <= 6; i++) {
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: box.width * (0.85 - 0.07 * i), y, id: 1 }] })
    await page.waitForTimeout(16)
  }
  // Mid-drag: the current page and the next one both show their Play (or Details) button on the screen.
  const shown = await page.evaluate(() => Array.from(document.querySelectorAll('.ph-page')).filter((p) => p === document.querySelector('.ph-page[data-current]') || (p as HTMLElement).dataset.mark === 'next').map((p) => {
    const b = p.querySelector<HTMLElement>('[data-hero-play]') ?? p.querySelector<HTMLElement>('[data-hero-details]')!
    const r = b.getBoundingClientRect()
    const s = getComputedStyle(b)
    let o = 1
    for (let e: HTMLElement | null = b; e; e = e.parentElement) o *= Number(getComputedStyle(e).opacity)
    return { onScreen: r.right > 0 && r.left < innerWidth && r.width > 0, opacity: o, visible: s.visibility === 'visible' }
  }))
  expect(shown).toHaveLength(2)
  for (const b of shown) expect(b).toEqual({ onScreen: true, opacity: 1, visible: true })
  await page.screenshot({ path: '/tmp/kow-phone-shots/hero-mid-swipe-390.png' })
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
  await page.waitForTimeout(800)
  // The next page slid in as it was: the same node is now the current one, and no button left the page.
  await expect(current).toHaveAttribute('data-mark', 'next')
  expect(await page.evaluate(() => (window as unknown as { removedButtons: number }).removedButtons)).toBe(0)
  // The clear art (or the title text) stays in its box: at most 60% of the width (280px) and 72px tall.
  for (const logo of await hero.locator('.ph-name-box').all()) {
    const r = (await logo.boundingBox())
    if (!r || r.width === 0) continue
    expect(r.width).toBeLessThanOrEqual(Math.min(390 * 0.6, 280) + 1)
    expect(r.height).toBeLessThanOrEqual(72 + 1)
  }
  for (const img of await current.locator('.ph-logo').all()) {
    const r = (await img.boundingBox())!
    expect(r.width).toBeLessThanOrEqual(Math.min(390 * 0.6, 280) + 1)
    expect(r.height).toBeLessThanOrEqual(72 + 1)
  }
  // The copy takes at most about 40% of the hero.
  const copy = (await current.locator('.ph-copy').boundingBox())!
  expect(copy.height).toBeLessThanOrEqual(box.height * 0.4 + 1)
  await page.context().close()
})

/** True when the top bar's and the tab strip's places are covered by the sheet (its dialog). */
const chromeCovered = (page: Page) => page.evaluate(() => ([[195, 30], [195, innerHeight - 30]] as const).every(([x, y]) => !!document.elementFromPoint(x, y)?.closest('dialog')))

test('390 px: a title opens as a sheet over Home: no top bar or tab strip, X and a swipe close it to the same scroll, a direct load has Home under it', async ({ browser }) => {
  const page = await adminPhone(browser)
  await page.goto(appUrl('/'))
  await expect(page.locator('.hm-main > .hero')).toBeVisible()
  await page.evaluate(() => window.scrollTo(0, 300))
  await page.waitForTimeout(300)
  const scrolled = await page.evaluate(() => window.scrollY)
  const card = page.locator('.hm-shelf .hm-open').first()
  await card.tap()
  const sheet = page.locator('.td-sheet-page')
  await expect(sheet).toBeVisible()
  await expect(page).toHaveURL(/#\/title\//)
  const titleRoute = page.url().replace(/^.*#/, '')
  await expect(page.locator('.hm-main > .hero')).toHaveCount(1) // Home stays underneath
  await page.waitForTimeout(700)
  expect(await chromeCovered(page), 'the top bar and the tab strip are under the sheet').toBe(true)
  await expect(sheet.locator('.drawer-head--float').getByRole('button', { name: 'Close' })).toBeVisible()
  await expect(sheet.locator('.drawer-grab, .drawer-head--sheet')).toHaveCount(0)
  await page.screenshot({ path: '/tmp/kow-phone-shots/title-sheet-top-390.png' })
  await sheet.locator('.drawer-body').evaluate((el) => el.scrollTo(0, 400))
  await page.waitForTimeout(300)
  await page.screenshot({ path: '/tmp/kow-phone-shots/title-sheet-scrolled-390.png' })
  await sheet.locator('.drawer-body').evaluate((el) => el.scrollTo(0, 0))
  await sheet.locator('.drawer-head--float').getByRole('button', { name: 'Close' }).tap()
  await expect(sheet).toHaveCount(0)
  await expect(page).toHaveURL(/#\/$/)
  expect(await page.evaluate(() => window.scrollY), 'Home is where it was').toBe(scrolled)

  // Again, right away, and a swipe down from the top of the content closes it, to where the page was before the tap.
  const before = await page.evaluate(() => window.scrollY)
  await card.tap()
  await expect(sheet).toBeVisible()
  expect(await page.evaluate(() => -parseFloat(document.body.style.top || '0')), 'the tap did not scroll Home').toBe(before)
  await page.waitForTimeout(700)
  // A Continue watching card opens a series at its episode: go to the top of the content first.
  await sheet.locator('.drawer-body').evaluate((el) => el.scrollTo(0, 0))
  await swipeDown(page, sheet.locator('.td-ph-top'))
  await expect(sheet).toHaveCount(0)
  await page.waitForTimeout(500)
  expect(await page.evaluate(() => window.scrollY), 'Home is where it was').toBe(before)

  // A direct load: the sheet over Home.
  await page.goto(appUrl(titleRoute))
  await page.reload()
  await expect(sheet).toBeVisible()
  await expect(page.locator('.hm-main > .hero')).toHaveCount(1)
  await page.waitForTimeout(700)
  await page.screenshot({ path: '/tmp/kow-phone-shots/title-sheet-over-home-390.png' })
  await sheet.locator('.drawer-head--float').getByRole('button', { name: 'Close' }).tap()
  await expect(sheet).toHaveCount(0)
  await expect(page).toHaveURL(/#\/$/)
  await page.context().close()
})

test('390 px: the episode drawer opens over the title sheet and closes back to it', async ({ browser }) => {
  const page = await adminPhone(browser)
  const id = await twoSeasonShow(page)
  await page.goto(appUrl('/'))
  await expect(page.locator('.hm-main > .hero')).toBeVisible()
  await page.goto(appUrl(`/title/${id}`))
  const sheet = page.locator('.td-sheet-page')
  await expect(sheet).toBeVisible()
  const row = sheet.locator('.td-pep:not(.is-missing)').first()
  await row.scrollIntoViewIfNeeded()
  await page.waitForTimeout(400)
  await page.screenshot({ path: '/tmp/kow-phone-shots/title-sheet-episodes-390.png' })
  await row.locator('button').tap()
  const episode = page.locator('.td-sheet')
  await expect(episode).toBeVisible()
  await page.waitForTimeout(700)
  await page.screenshot({ path: '/tmp/kow-phone-shots/episode-drawer-390.png' })
  await episode.locator('.drawer-head').getByRole('button', { name: 'Close' }).tap()
  await expect(episode).toHaveCount(0)
  await expect(sheet).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.hasAttribute('data-scroll-locked')), 'the title sheet still holds the lock').toBe(true)
  await sheet.locator('.drawer-head--float').getByRole('button', { name: 'Close' }).tap()
  await expect(sheet).toHaveCount(0)
  expect(await page.evaluate(() => document.documentElement.hasAttribute('data-scroll-locked'))).toBe(false)
  await page.context().close()
})

/** A request as moss lists it, for pages that mock the request lists. */
function fakeRequest(id: string, over: Record<string, unknown>) {
  const at = '2026-01-01T00:00:00Z'
  return {
    id, user_id: 'u1', requested_by: 'maya', metadata_id: `m-${id}`, title: id, year: 2021, kind: 'movie', library_id: 'l1', profile_id: 'p1',
    season: null, episodes: [], state: 'pending', reason: null, grab_id: null, approved_by: null, searched_at: null, created_at: at, updated_at: at,
    options: {}, searching: false, job_id: null, episodes_total: null, episodes_covered: null, next_search_at: null, ...over,
  }
}

/** Answer GET /api/v1/requests from `rows` as moss does (filter by `state`, cap at `limit`, count in `total`); other
    methods are refused so that no test changes a real request. */
async function mockRequests(page: Page, rows: ReturnType<typeof fakeRequest>[]) {
  await page.route(/\/api\/v1\/requests(\?|$)/, (route) => {
    if (route.request().method() !== 'GET') return route.abort()
    const query = new URL(route.request().url()).searchParams
    const states = query.get('state')?.split(',')
    const matching = rows.filter((r) => !states || states.includes(r.state as string))
    return route.fulfill({ json: { items: matching.slice(0, Number(query.get('limit') ?? Infinity)), total: matching.length } })
  })
}

test('390 px: the Requests sections fit the width; an in-progress row has its stage and actions on one line', async ({ browser }) => {
  const page = await adminPhone(browser)
  await mockRequests(page, [
    fakeRequest('Arcane', { kind: 'episode', season: 2, episodes: [1, 2, 3] }),
    fakeRequest('A Very Long Title For A Small Independent Documentary About Rivers', {}),
    fakeRequest('Severance', { state: 'wanted', kind: 'episode', season: 2, episodes_total: 10, episodes_covered: 3, job_id: 'j1' }),
    fakeRequest('Past Lives', { state: 'wanted' }),
    fakeRequest('Harbor', { state: 'available' }),
    fakeRequest('Cats', { state: 'declined', reason: 'Not on this server' }),
  ])
  await page.goto(appUrl('/admin/requests'))
  const cards = page.locator('.rq-card')
  await expect(cards).toHaveCount(2)
  await noSideways(page)
  const [first, second] = [(await cards.nth(0).boundingBox())!, (await cards.nth(1).boundingBox())!]
  expect(second.y, 'one card across').toBeGreaterThan(first.y + first.height - 1)
  expect(first.width, 'a card takes the width less the gutters').toBeGreaterThan(390 - 2 * 24)
  const approve = (await cards.nth(0).getByRole('button', { name: /^Approve/ }).boundingBox())!
  expect(approve.height, 'a tap target').toBeGreaterThanOrEqual(28)

  const row = page.locator('.rq-row', { hasText: 'Past Lives' })
  const stage = (await row.locator('.rq-row-state').boundingBox())!
  const search = (await row.getByRole('button', { name: /^Search now/ }).boundingBox())!
  expect(Math.abs(stage.y + stage.height / 2 - (search.y + search.height / 2)), 'the stage and Search now on one line').toBeLessThanOrEqual(4)
  expect(search.x + search.width).toBeLessThanOrEqual(390)

  const closed = (await page.locator('.rq-closed-head').boundingBox())!
  expect(closed.height, 'Closed is one line').toBeLessThanOrEqual(48)
  await page.screenshot({ path: '/tmp/kow-phone-shots/requests-390.png', fullPage: true })
  await page.context().close()
})

test('390 px: with nothing waiting and nothing in progress, Requests shows one "All caught up" panel', async ({ browser }) => {
  const page = await adminPhone(browser)
  await mockRequests(page, [fakeRequest('Harbor', { state: 'available' })])
  await page.goto(appUrl('/admin/requests'))
  await expect(page.getByRole('region', { name: 'All caught up' })).toBeVisible()
  await expect(page.locator('.rq-quiet')).toHaveCount(0)
  await expect(page.getByRole('region', { name: 'Recently added' })).toBeVisible()
  await noSideways(page)
  await page.context().close()
})

test('390 px: Requests with none centres its message in the free space, and the page does not scroll', async ({ browser }) => {
  const page = await adminPhone(browser)
  await page.route(/\/api\/v1\/requests(\?|$)/, (route) => (route.request().method() === 'GET' ? route.fulfill({ json: { items: [], total: 0 } }) : route.continue()))
  await page.goto(appUrl('/admin/requests'))
  const empty = page.locator('.kow-empty')
  await expect(empty).toBeVisible()
  await page.waitForTimeout(400)
  const m = await page.evaluate(() => {
    const box = document.querySelector('.kow-empty')!
    const text = box.querySelector('.kow-empty-text')!.getBoundingClientRect()
    const tabs = document.querySelector('.ph-rail, nav[aria-label="Main"]')?.getBoundingClientRect()
    const above = box.getBoundingClientRect().top
    return { centre: text.top + text.height / 2, top: above, bottom: tabs ? tabs.top : innerHeight, scroll: document.documentElement.scrollHeight, height: innerHeight }
  })
  const free = m.bottom - m.top
  expect(Math.abs(m.centre - (m.top + free / 2)), 'the message sits in the middle of the free space').toBeLessThanOrEqual(free * 0.1)
  expect(m.scroll, 'the page does not scroll').toBeLessThanOrEqual(m.height)
  await page.screenshot({ path: '/tmp/kow-phone-shots/empty-requests-390.png' })
  await page.context().close()
})

test('390 px: the host taps a member for Make host and Remove from room; Room settings is a grouped list with no Members', async ({ peer }) => {
  const host = await peer({ phone: true })
  const guest = await peer()
  const made = await host.context.request.post(`${servers().appUrl}/api/v1/watch-party/rooms`, { data: { name: 'Phone room' } })
  expect(made.ok()).toBeTruthy()
  const { code } = (await made.json()) as { code: string }
  await guest.page.goto(appUrl(`/watch-party/${code}`))
  await guest.page.getByRole('button', { name: 'Join room' }).click()
  await host.page.goto(appUrl('/'))
  const pill = host.page.getByRole('banner').getByRole('button', { name: /^Watch Party, 2 members/ })
  await expect(pill).toBeVisible()
  await pill.tap()
  const drawer = host.page.getByRole('dialog', { name: 'Phone room' })
  await expect(drawer).toBeVisible()
  await host.page.waitForTimeout(600)
  await drawer.getByRole('button', { name: new RegExp(`^${guest.user.username}.*Actions$`) }).tap()
  const menu = host.page.getByRole('menu', { name: new RegExp(`Actions for ${guest.user.username}`) })
  await expect(menu.getByRole('menuitem', { name: 'Make host' })).toBeVisible()
  await expect(menu.getByRole('menuitem', { name: 'Remove from room' })).toBeVisible()
  await host.page.screenshot({ path: '/tmp/kow-phone-shots/watch-party-member-menu-390.png' })
  await host.page.keyboard.press('Escape')
  await drawer.locator('.drawer-head').getByRole('button', { name: 'Settings' }).tap()
  const settings = host.page.getByRole('dialog', { name: 'Room Settings' })
  await expect(settings).toBeVisible()
  await expect(settings.getByRole('list', { name: /members/i })).toHaveCount(0)
  for (const group of ['Playback', 'Joining', 'Waiting']) await expect(settings.getByRole('region', { name: group })).toBeVisible()
  // Rows are 48 to 52 px; groups are 24 px apart.
  const row = (await settings.locator('.kow-srow').first().boundingBox())!
  expect(row.height).toBeGreaterThanOrEqual(48)
  expect(row.height).toBeLessThanOrEqual(52)
  await host.page.waitForTimeout(400)
  await host.page.screenshot({ path: '/tmp/kow-phone-shots/watch-party-settings-390.png' })
  // The value menu saves: Who Can Join → Closed.
  await settings.getByRole('button', { name: 'Who Can Join: Open' }).tap()
  await host.page.getByRole('menuitemradio', { name: 'Closed' }).tap()
  await expect(settings.getByRole('button', { name: 'Who Can Join: Closed' })).toBeVisible()
  await expect(settings.getByRole('region', { name: 'Joining' })).toContainText('People need the code or an invite.')
})

test('390 px: screenshots of the hero (wide, no clear art), a movie title sheet, and admin Library rows', async ({ browser }) => {
  const page = await adminPhone(browser)
  await page.goto(appUrl('/'))
  await expect(page.locator('.ph-page[data-current]')).toBeVisible()
  await page.waitForTimeout(1500)
  await page.setViewportSize({ width: 720, height: 600 })
  await page.waitForTimeout(800)
  await page.screenshot({ path: '/tmp/kow-phone-shots/hero-wide-720.png' })
  await page.setViewportSize({ width: 390, height: 844 })
  // No clear art: the title text sits in the same box.
  const noLogo = /\/api\/v1\/(movies|series)\/[^/?]+$/
  await page.route(noLogo, async (route) => {
    const res = await route.fetch()
    const body = (await res.json()) as Record<string, unknown>
    await route.fulfill({ response: res, json: { ...body, logo_url: null } })
  })
  await page.reload()
  await expect(page.locator('.ph-page[data-current] .ph-name-text')).toBeVisible({ timeout: 15_000 })
  const box = (await page.locator('.ph-page[data-current] .ph-name-box').boundingBox())!
  expect(box.width).toBeLessThanOrEqual(Math.min(390 * 0.6, 280) + 1)
  expect(box.height).toBeLessThanOrEqual(73)
  await page.waitForTimeout(800)
  await page.screenshot({ path: '/tmp/kow-phone-shots/hero-no-logo-390.png' })
  await page.unroute(noLogo)
  // A movie in the sheet: the labelled actions.
  const libs = (await (await page.context().request.get(`${servers().appUrl}/api/v1/libraries`)).json()) as { items: { id: string }[] }
  let movieId = ''
  for (const lib of libs.items) {
    const titles = (await (await page.context().request.get(`${servers().appUrl}/api/v1/libraries/${lib.id}/titles`, { params: { limit: 20 } })).json()) as { items?: { kind: string; id: string }[] }
    movieId = titles.items?.find((t) => t.kind === 'movie')?.id ?? ''
    if (movieId) break
  }
  if (movieId) {
    await page.goto(appUrl(`/title/${movieId}`))
    const sheet = page.locator('.td-sheet-page')
    await expect(sheet.getByRole('group', { name: 'Title actions' })).toBeVisible()
    for (const act of await sheet.locator('.td-ph .la-act').all()) await expect(act.locator('.la-label')).toBeVisible()
    await page.waitForTimeout(800)
    await page.screenshot({ path: '/tmp/kow-phone-shots/title-movie-labelled-actions-390.png' })
  }
  await page.goto(appUrl('/admin/library'))
  await expect(page.locator('.library-card-toggle').first()).toBeVisible()
  await page.waitForTimeout(500)
  await page.screenshot({ path: '/tmp/kow-phone-shots/admin-library-rows-390.png' })
  await page.context().close()
})
