// The phone layout at 390 px (touch emulated): the tab bar, Search, More, Watch Party, the Home hero and rows, the
// Library tab, a show's page with its episode sheet, the player's tap, and the admin portal in the app's tab bar.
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

/** Waits until nothing in the sheet moves any more (it slides in from the bottom edge). */
const slidIn = (sheet: Locator) => sheet.evaluate((el) => Promise.all(el.getAnimations({ subtree: true }).filter((a) => a.effect?.getComputedTiming().iterations !== Infinity).map((a) => a.finished.catch(() => undefined))).then(() => undefined))

const noSideways = async (page: Page) => {
  const o = await page.evaluate(() => ({ scroll: document.documentElement.scrollWidth, width: innerWidth }))
  expect(o.scroll, 'the page is wider than the screen').toBeLessThanOrEqual(o.width)
}

const fontPx = (field: Locator) => field.evaluate((el) => parseFloat(getComputedStyle(el).fontSize))

/** The bottom bar with the pages it has until the person chooses others (Preferences, Layout, Bottom bar). */
const TABS = ['Home', 'Library', 'Search', 'Calendar', 'More']
const tabNames = (page: Page) => page.getByRole('navigation', { name: 'Main' }).locator('.side-rail-list > li:visible > a')

test('390 px: the tab bar goes to Library, More and Search; the Search tab puts the cursor in the one field, which searches and clears', async ({ peer }) => {
  const { page } = await peer({ phone: true })
  await page.goto(appUrl('/'))
  const tabs = page.getByRole('navigation', { name: 'Main' })
  await expect(tabNames(page)).toHaveText(TABS, { useInnerText: true })
  await expect(tabs.getByRole('link', { name: 'Home' })).toHaveAttribute('aria-current', 'page')
  await noSideways(page)

  await tabs.getByRole('link', { name: 'Library' }).tap()
  await expect(page).toHaveURL(/#\/library$/)
  await expect(tabs.getByRole('link', { name: 'Library' })).toHaveAttribute('aria-current', 'page')
  await noSideways(page)

  await tabs.getByRole('link', { name: 'More' }).tap()
  await expect(page).toHaveURL(/#\/more$/)
  await expect(tabs.getByRole('link', { name: 'More' })).toHaveAttribute('aria-current', 'page')
  await expect(page.getByRole('button', { name: 'Preferences' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Sign Out' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Server Settings' })).toHaveCount(0) // not an admin
  await noSideways(page)

  await tabs.getByRole('link', { name: 'Search' }).tap()
  await expect(page).toHaveURL(/#\/search$/)
  await expect(tabs.getByRole('link', { name: 'Search' })).toHaveAttribute('aria-current', 'page')
  const field = page.getByRole('searchbox', { name: 'Search' })
  await expect(field).toBeFocused()
  expect(await fontPx(field), 'iOS zooms into a field under 16px').toBeGreaterThanOrEqual(16)
  await expect(page.locator('input[type="search"]')).toHaveCount(1) // one field: the one that opened the keyboard is gone
  await field.fill('farm')
  await field.press('Enter')
  await expect(page).toHaveURL(/#\/search\?q=farm$/)
  await noSideways(page)
  await field.tap()
  await page.getByRole('button', { name: 'Clear Search' }).tap()
  await expect(field).toHaveValue('')
  await expect(field).toBeFocused()
  await expect(page).toHaveURL(/#\/search$/)
  await tabs.getByRole('link', { name: 'More' }).tap()
  await expect(page).toHaveURL(/#\/more$/)
})

test('390 px: Sign Out on More asks first, then returns to the sign-in page', async ({ peer }) => {
  const { page } = await peer({ phone: true })
  await page.goto(appUrl('/more'))
  const ask = page.getByRole('alertdialog', { name: 'Sign Out?' })
  await page.getByRole('main').getByRole('button', { name: 'Sign Out' }).tap()
  await ask.getByRole('button', { name: 'Cancel' }).tap()
  await expect(ask).toHaveCount(0)
  await expect(page).toHaveURL(/#\/more$/)
  await page.getByRole('main').getByRole('button', { name: 'Sign Out' }).tap()
  await ask.getByRole('button', { name: 'Sign Out' }).tap()
  await expect(page.getByRole('heading', { name: /^Sign in/ })).toBeVisible()
})

test('390 px: Watch Party opens from More and goes back to it; a member is back in their room by itself after a reload', async ({ peer }) => {
  const { page, context } = await peer({ phone: true })
  await page.goto(appUrl('/more'))
  const tabs = page.getByRole('navigation', { name: 'Main' })
  const row = page.getByRole('main').getByRole('button', { name: 'Watch Party', exact: true })
  await row.tap()
  await expect(page).toHaveURL(/#\/watch-party$/)
  await expect(page.getByRole('heading', { name: 'Watch Party', level: 1 })).toBeVisible()
  await expect(tabs.getByRole('link', { name: 'More' })).toHaveAttribute('aria-current', 'page') // it has no tab of its own
  await page.getByRole('button', { name: 'Join With Code' }).tap()
  expect(await fontPx(page.getByRole('textbox', { name: 'Join With a Code' })), 'iOS zooms into a field under 16px').toBeGreaterThanOrEqual(16)
  await expect(page.getByRole('button', { name: 'Resume', exact: true })).toHaveCount(0)
  await noSideways(page)
  await page.getByRole('banner').getByRole('button', { name: 'Back' }).tap()
  await expect(page).toHaveURL(/#\/more$/)

  // A room this person is in (made elsewhere): after a reload the page is in it by itself, with no Resume step.
  const made = await context.request.post(`${servers().appUrl}/api/v1/watch-party/rooms`, { data: { name: 'Phone room' } })
  expect(made.ok()).toBeTruthy()
  await page.goto(appUrl('/'))
  await page.reload()
  await expect(tabs.getByRole('link', { name: 'More, in a Watch Party room' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Resume', exact: true })).toHaveCount(0)
  await page.screenshot({ path: '/tmp/kow-phone-shots/home-in-room-390.png' })

  await tabs.getByRole('link', { name: /^More/ }).tap()
  await row.tap()
  await expect(page).toHaveURL(/#\/watch-party$/)
  await expect(page.getByRole('list', { name: 'Members' }).locator('.wp-member')).toHaveCount(1)
  // The room's name with Settings at the right end of its row.
  const name = page.getByRole('heading', { name: 'Phone room', level: 1 })
  await expect(name).toBeVisible()
  const settings = page.getByRole('main').getByRole('button', { name: 'Settings' })
  const [n, g] = [(await name.boundingBox())!, (await settings.boundingBox())!]
  expect(g.y < n.y + n.height && g.y + g.height > n.y && g.x >= n.x + n.width - 1, "Settings is on the name's row, after it").toBe(true)
  await noSideways(page)
  await page.screenshot({ path: '/tmp/kow-phone-shots/watch-party-page-in-room-host-390.png' })
  await expect(page.getByRole('region', { name: 'Queue' })).toBeVisible()
  await settings.tap()
  await expect(page).toHaveURL(/#\/watch-party\/settings$/)
  await page.getByRole('button', { name: 'Leave Room' }).tap()
  await expect(page.getByRole('alertdialog', { name: 'Leave or end the room?' }).getByRole('button', { name: 'End Room' })).toBeVisible()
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

/** A series the admin can see with two seasons or more, found through the API. `plays`: its files are on the disk. The suite's
    copy of the data has no download clients, so a file that streams from one (it has a `health`) cannot play. */
async function twoSeasonShow(page: Page, { plays = false } = {}): Promise<string> {
  const api = page.context().request
  const libs = (await (await api.get(`${servers().appUrl}/api/v1/libraries`)).json()) as { items: { id: string }[] }
  for (const lib of libs.items) {
    const titles = (await (await api.get(`${servers().appUrl}/api/v1/libraries/${lib.id}/titles`, { params: { limit: 50 } })).json()) as { items?: { kind: string; id: string }[] }
    for (const t of titles.items ?? []) {
      if (t.kind !== 'series') continue
      const s = (await (await api.get(`${servers().appUrl}/api/v1/series/${t.id}`)).json()) as { seasons?: { number: number }[] }
      if ((s.seasons ?? []).filter((x) => x.number > 0).length < 2) continue
      if (!plays) return t.id
      const files = (await (await api.get(`${servers().appUrl}/api/v1/admin/series/${t.id}/files`)).json()) as { items: { health: object | null }[] }
      if (files.items.length && files.items.every((f) => f.health === null)) return t.id
    }
  }
  throw new Error(`The data has no series with two seasons${plays ? ' and all its files on the disk' : ''}.`)
}

test('390 px: a show is one page; a season swaps the episodes; the episode\'s page swipes away to the right, and plays; a tap on the picture only toggles the controls', async ({ browser }) => {
  const page = await adminPhone(browser)
  const id = await twoSeasonShow(page, { plays: true })
  await page.goto(appUrl(`/title/${id}`))
  await expect(page.locator('.tt-hero')).toBeVisible()
  // A title is a sheet at phone width: a round X at its top left, no top bar.
  const titleSheet = page.locator('.td-sheet-page')
  await expect(titleSheet.locator('.drawer-head--float').getByRole('button', { name: 'Close' })).toBeVisible()
  const list = page.getByRole('region', { name: 'Episodes' })
  await expect(list.locator('.td-chip').first()).toBeVisible()
  await expect(list.locator('.td-pep').first()).toBeVisible()
  await noSideways(page)

  const before = await list.locator('.td-pep b').first().textContent()
  const otherName = (await list.locator('.td-chip[aria-pressed="false"]').first().textContent())!
  const other = list.getByRole('group', { name: 'Season' }).getByRole('button', { name: otherName, exact: true }) // a step at the foot of the list has the name too
  await other.tap()
  await expect(other).toHaveAttribute('aria-pressed', 'true')
  await expect.poll(() => list.locator('.td-pep b').first().textContent()).not.toBe(before)

  const row = list.locator('.td-pep:not(.is-missing)').first()
  const name = (await row.locator('b').textContent())!
  const openEpisode = async () => {
    await row.locator('button').tap()
    const sheet = page.locator('.ep')
    await expect(sheet.locator('.ep-words h3')).toHaveText(name)
    await page.waitForTimeout(600) // the page has slid in
    return sheet
  }
  const scroller = titleSheet.locator('.drawer-body')
  await row.scrollIntoViewIfNeeded() // now, so that the tap on it does not scroll
  const scrollBefore = await scroller.evaluate((el) => el.scrollTop)
  expect(scrollBefore).toBeGreaterThan(0)
  let sheet = await openEpisode()
  await expect.poll(() => sheet.boundingBox(), 'an episode is a page of the whole screen').toEqual({ x: 0, y: 0, ...page.viewportSize()! })
  // The still runs to the top edge, with a round Back over its top left corner.
  const x = (await sheet.locator('.drawer-head--float').getByRole('button', { name: 'Back' }).boundingBox())!
  const still = (await sheet.locator('.ep-pic').boundingBox())!
  expect(Math.abs(still.y), 'the still starts at the top').toBeLessThanOrEqual(1)
  expect(x.y >= still.y && x.y + x.height <= still.y + still.height && x.x + x.width < 390 / 2, 'Back is over the still, at its left').toBe(true)
  // The title behind it does not scroll, a swipe down does not close the page, and a short one to the right does not either.
  await swipe(page, 195, 600, 195, 300)
  await swipe(page, 195, 200, 195, 700)
  await expect(sheet).toBeVisible()
  await swipe(page, 8, 500, 300, 500)
  await expect(sheet).toHaveCount(0)
  expect(await scroller.evaluate((el) => el.scrollTop), 'the title sheet is where it was').toBe(scrollBefore)

  sheet = await openEpisode()
  await sheet.getByRole('button', { name: /^(Play|Resume)/ }).first().tap()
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

test('390 px: admin has the app\'s tab bar with More current and no top bar; Back goes to the Server Settings list, whose rows open the pages', async ({ browser }) => {
  const page = await adminPhone(browser)
  await page.goto(appUrl('/admin/dashboard'))
  const nav = page.getByRole('navigation', { name: 'Main' })
  await expect(tabNames(page)).toHaveText(TABS, { useInnerText: true })
  await expect(nav.getByRole('link', { name: 'More' })).toHaveAttribute('aria-current', 'page')
  await expect(page.locator('header.topbar')).toBeHidden()
  const bar = page.locator('header.ph-bar')
  await expect(bar.getByRole('button')).toHaveCount(1) // Back alone
  await bar.getByRole('button', { name: 'Back to Server Settings' }).tap()
  await expect(page).toHaveURL(/#\/more\/system$/)
  await expect(page.getByRole('heading', { name: 'Server Settings' })).toBeVisible()
  await page.getByRole('main').getByRole('button', { name: 'Users' }).tap()
  await expect(page).toHaveURL(/#\/admin\/users$/)
  // The page opened from the list adds no tab.
  await expect(tabNames(page)).toHaveText(TABS, { useInnerText: true })
  await expect(nav.getByRole('link', { name: 'More' })).toHaveAttribute('aria-current', 'page')
  await nav.getByRole('link', { name: 'Home' }).tap()
  await expect(page).toHaveURL(/#\/$/)
  await page.context().close()
})

test('800 px with a mouse: the admin rail is a bottom bar with Dashboard, Library, Requests, Downloads and More under the wide header; a page from More adds no tab', async ({ browser }) => {
  // No touch: a touch screen of this size is a tablet, which has the phone layout.
  const context = await browser.newContext({ viewport: { width: 800, height: 900 } })
  expect((await context.request.post(`${servers().appUrl}/api/v1/auth/login`, { data: ADMIN })).ok(), 'admin sign-in').toBeTruthy()
  const page = await context.newPage()
  await page.goto(appUrl('/admin/dashboard'))
  const nav = page.getByRole('navigation', { name: 'Main' }).and(page.locator('.side-rail'))
  const links = nav.locator('.side-rail-list > li:visible > a')
  const main = ['Dashboard', 'Library', 'Requests', 'Downloads', 'More']
  await expect(links).toHaveText(main, { useInnerText: true })
  await expect(page.locator('header.ph-bar')).toHaveCount(0)
  await expect(page.locator('header.topbar')).toBeVisible()
  await nav.getByRole('link', { name: 'More' }).click()
  await page.getByRole('main').getByRole('button', { name: 'Jobs' }).click()
  await expect(page).toHaveURL(/#\/admin\/jobs$/)
  await expect(links).toHaveText(main, { useInnerText: true })
  await expect(nav.getByRole('link', { name: 'More' })).toHaveAttribute('aria-current', 'page')
  await context.close()
})

test('390 px: on admin pages with settings, the settings button is on the title row at the far right of the content', async ({ browser }) => {
  const page = await adminPhone(browser)
  for (const [path, name] of [['/admin/download', 'Downloads Settings'], ['/admin/requests', 'Requests Settings'], ['/admin/library', 'Library Settings'], ['/admin/requests/profiles', 'Requests Settings']] as const) {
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

test('390 px: admin Library rows are compact and open their details in a sheet', async ({ browser }) => {
  const page = await adminPhone(browser)
  await page.goto(appUrl('/admin/library'))
  const row = page.locator('.library-card-header').first()
  await expect(row).toBeVisible()
  const [r, m] = [(await row.boundingBox())!, (await row.getByRole('button', { name: /^Actions for/ }).boundingBox())!]
  expect(r.height, 'a row is at most 64px').toBeLessThanOrEqual(64)
  expect(Math.abs(m.y + m.height / 2 - (r.y + r.height / 2)), 'the menu is in the middle of the row').toBeLessThanOrEqual(2)
  await expect(page.locator('.library-card-path:visible')).toHaveCount(0)
  await row.tap()
  await expect(page.locator('.library-sheet')).toBeVisible()
  await page.keyboard.press('Escape')
  const tools = await page.locator('.kow-page-title, .toolbar-tools').first().locator('button:visible').count()
  expect(tools).toBeLessThanOrEqual(4)
  await page.context().close()
})

test('390 px: the Watch Party panel in the player is the shared bottom drawer, over the player; its X and a swipe close it', async ({ peer, movie }) => {
  const { page, context } = await peer({ phone: true })
  const made = await context.request.post(`${servers().appUrl}/api/v1/watch-party/rooms`, { data: { name: 'Player room' } })
  expect(made.ok()).toBeTruthy()
  await page.goto(appUrl('/'))
  await expect(page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'More, in a Watch Party room' })).toBeVisible()
  await page.goto(appUrl(`/title/${movie.id}`))
  await page.locator('.td-sheet-page').getByRole('button', { name: /^Play/ }).first().tap() // the title is a sheet over Home
  await waitForPlayer(page)
  await expect(page.locator('.pl[data-mode="full"]')).toBeVisible()
  // A tap on the picture brings the controls up; then the Watch Party button.
  const watchParty = page.locator('.pl .wp-btn--player')
  const openPanel = async () => {
    await expect.poll(async () => {
      if (await page.locator('.pl[data-up]').count() === 0) await page.locator('.pl-video').tap()
      return page.locator('.pl[data-up]').count()
    }).toBe(1)
    await watchParty.tap()
  }
  await openPanel()
  const sheet = page.getByRole('dialog', { name: 'Player room' })
  await expect(sheet).toBeVisible()
  await expect(sheet.locator('.drawer.drawer-bottom')).toHaveCount(1)
  await expect(sheet.locator('.drawer-head').getByRole('button', { name: 'Close' })).toBeVisible()
  await expect(sheet.locator('.drawer-head').getByRole('button', { name: 'Settings' })).toBeVisible()
  await expect(page.locator('.pl .wp-pop')).toHaveCount(0) // not the floating box
  await page.waitForTimeout(600)
  const hit = await page.evaluate(() => { const d = document.querySelector('.drawer-bottom')!.getBoundingClientRect(); return document.elementFromPoint(d.x + d.width / 2, d.y + 40)?.closest('.drawer-bottom') !== null })
  expect(hit, 'the drawer is over the player').toBe(true)
  const [x, c] = [(await sheet.locator('.drawer-head').getByRole('button', { name: 'Close' }).boundingBox())!, (await sheet.locator('.drawer-body > *').first().boundingBox())!]
  expect(x.y + x.height, 'the X sits above the content').toBeLessThanOrEqual(c.y + 1)
  await page.screenshot({ path: '/tmp/kow-phone-shots/player-watch-party-drawer-390.png' })
  await sheet.locator('.drawer-head').getByRole('button', { name: 'Close' }).tap()
  await expect(sheet).toHaveCount(0)
  await openPanel()
  await expect(sheet).toBeVisible()
  await slidIn(sheet)
  await swipeDown(page, sheet.locator('.drawer-head'))
  await expect(sheet).toHaveCount(0)
  await expect(page.locator('.pl[data-mode="full"]'), 'the player stays').toBeVisible()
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
  // A poster of a shelf. (A Continue watching card opens the episode's page over the title.)
  const card = page.locator('.hm-shelf').filter({ hasNot: page.getByRole('heading', { name: 'Continue Watching' }) }).locator('.hm-open').first()
  await card.evaluate((el) => window.scrollTo(0, window.scrollY + el.getBoundingClientRect().top - 200))
  await page.waitForTimeout(300)
  const scrolled = await page.evaluate(() => window.scrollY)
  await card.tap()
  const sheet = page.locator('.td-sheet-page')
  await expect(sheet).toBeVisible()
  await expect(page).toHaveURL(/#\/title\//)
  const titleRoute = page.url().replace(/^.*#/, '')
  await expect(page.locator('.hm-main > .hero')).toHaveCount(1) // Home stays underneath
  // While the poster grows into the sheet (a view transition), the browser finds no element but the root at any point.
  await expect.poll(() => chromeCovered(page), 'the top bar and the tab strip are under the sheet').toBe(true)
  await expect(sheet.locator('.drawer-head--float').getByRole('button', { name: 'Close' })).toBeVisible()
  await expect(sheet.locator('.drawer-head--sheet')).toHaveCount(0) // no title row: the X and the grab pill lie over the picture
  await expect(sheet.locator('.drawer-grab')).toHaveCount(1)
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

test('390 px: the episode\'s page opens over the title sheet and closes back to it', async ({ browser }) => {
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
  const episode = page.locator('.ep')
  await expect(episode).toBeVisible()
  await page.waitForTimeout(700)
  await page.screenshot({ path: '/tmp/kow-phone-shots/episode-page-390.png' })
  await episode.locator('.drawer-head--float').getByRole('button', { name: 'Back' }).tap()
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

test('390 px: the Requests sections fit the width; an in-progress row has its stage and then its actions under the name', async ({ browser }) => {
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
  const search = (await row.getByRole('button', { name: /^Search Now/ }).boundingBox())!
  const name = (await row.locator('.rq-row-main').boundingBox())!
  expect(stage.y, 'the stage is under the name').toBeGreaterThanOrEqual(name.y + name.height - 1)
  expect(search.y, 'Search now is under the stage').toBeGreaterThanOrEqual(stage.y + stage.height - 1)
  expect(Math.max(Math.abs(stage.x - name.x), Math.abs(search.x - name.x)), 'all three start on one line').toBeLessThanOrEqual(1)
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
  await expect(page.getByRole('region', { name: 'All Caught Up' })).toBeVisible()
  await expect(page.locator('.rq-quiet')).toHaveCount(0)
  await expect(page.getByRole('region', { name: 'Recently Added' })).toBeVisible()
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
    const tabs = document.querySelector('.ph-rail > .side-rail')!.getBoundingClientRect()
    const above = box.getBoundingClientRect().top
    return { centre: text.top + text.height / 2, top: above, bottom: tabs.top, scroll: document.querySelector('.canvas')!.scrollHeight, height: document.querySelector('.canvas')!.clientHeight }
  })
  const free = m.bottom - m.top
  expect(Math.abs(m.centre - (m.top + free / 2)), 'the message sits in the middle of the free space').toBeLessThanOrEqual(free * 0.1)
  expect(m.scroll, 'the page does not scroll').toBeLessThanOrEqual(m.height + 1)
  await page.screenshot({ path: '/tmp/kow-phone-shots/empty-requests-390.png' })
  await page.context().close()
})

test('390 px: the host taps a member for Make host and Remove from room; Room Settings is a list of sections with no Members, and a value menu saves', async ({ peer }) => {
  const host = await peer({ phone: true })
  const guest = await peer()
  const made = await host.context.request.post(`${servers().appUrl}/api/v1/watch-party/rooms`, { data: { name: 'Phone room' } })
  expect(made.ok()).toBeTruthy()
  const { code } = (await made.json()) as { code: string }
  await guest.page.goto(appUrl(`/watch-party/${code}`))
  await guest.page.getByRole('button', { name: 'Join Room' }).click()
  const { page } = host
  await page.goto(appUrl('/watch-party'))
  await expect(page.getByRole('heading', { name: 'Phone room', level: 1 })).toBeVisible()
  await expect(page.getByRole('list', { name: 'Members' }).locator('.wp-member')).toHaveCount(2)
  await page.getByRole('button', { name: new RegExp(`^${guest.user.username}.*Actions$`) }).tap()
  const menu = page.getByRole('menu', { name: new RegExp(`Actions for ${guest.user.username}`) })
  await expect(menu.getByRole('menuitem', { name: 'Make Host' })).toBeVisible()
  await expect(menu.getByRole('menuitem', { name: 'Remove From Room' })).toBeVisible()
  await page.screenshot({ path: '/tmp/kow-phone-shots/watch-party-member-menu-390.png' })
  await page.keyboard.press('Escape')
  await expect(menu).toHaveCount(0)

  const main = page.getByRole('main')
  await main.getByRole('button', { name: 'Settings' }).tap()
  await expect(page.getByRole('heading', { name: 'Room Settings', level: 1 })).toBeVisible()
  await expect(main.locator('.kow-more-row')).toHaveText(['Room', 'Playback', 'Device', 'Leave Room'])
  await expect(page.getByRole('list', { name: /members/i })).toHaveCount(0)
  await page.screenshot({ path: '/tmp/kow-phone-shots/watch-party-settings-390.png' })
  // Each section is a page of its own, with Back to the list.
  await main.getByRole('button', { name: 'Playback' }).tap()
  await expect(page.getByRole('heading', { name: 'Playback', level: 1 })).toBeVisible()
  await expect(main.getByRole('region', { name: 'Waiting' })).toBeVisible()
  await page.getByRole('banner').getByRole('button', { name: 'Back' }).tap()
  await expect(page).toHaveURL(/#\/watch-party\/settings$/)
  await main.getByRole('button', { name: 'Room', exact: true }).tap()
  const joining = main.getByRole('region', { name: 'Joining' })
  await expect(joining).toBeVisible()
  // A row is 48 to 52 px.
  const row = (await joining.locator('.kow-srow').first().boundingBox())!
  expect(row.height).toBeGreaterThanOrEqual(48)
  expect(row.height).toBeLessThanOrEqual(52)
  // The value menu saves: Who Can Join → Closed.
  await joining.getByRole('button', { name: 'Who Can Join: Open' }).tap()
  await page.getByRole('menuitemradio', { name: 'Closed' }).tap()
  await expect(joining.getByRole('button', { name: 'Who Can Join: Closed' })).toBeVisible()
  await expect(joining).toContainText('People need the code or an invite.')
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
  // No clear art: the title text sits in the same box. The hero reads the art from the title, or from the title's Continue
  // watching entry. A new phone: this one has saved what its Home showed, the clear art with it.
  const plain = await adminPhone(browser)
  const noLogo = /\/api\/v1\/((movies|series)\/[^/?]+$|continue-watching(\?|$))/
  await plain.route(noLogo, async (route) => {
    const res = await route.fetch()
    const body = (await res.json()) as { logo_url?: string; items?: { logo_url?: string }[] }
    for (const title of [body, ...(body.items ?? [])]) delete title.logo_url
    await route.fulfill({ response: res, json: body })
  })
  await plain.goto(appUrl('/'))
  await expect(plain.locator('.ph-page[data-current] .ph-name-text')).toBeVisible({ timeout: 15_000 })
  const box = (await plain.locator('.ph-page[data-current] .ph-name-box').boundingBox())!
  expect(box.width).toBeLessThanOrEqual(Math.min(390 * 0.6, 280) + 1)
  expect(box.height).toBeLessThanOrEqual(73)
  await plain.waitForTimeout(800)
  await plain.screenshot({ path: '/tmp/kow-phone-shots/hero-no-logo-390.png' })
  await plain.context().close()
  // A movie in the sheet: the large button and the "…", twice.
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
    await expect(sheet.locator('.tt-acts').getByRole('button', { name: /^(Play|Resume)/ })).toBeVisible()
    await expect(sheet.getByRole('button', { name: 'More Actions' }), 'in the bar and beside Play').toHaveCount(2)
    await page.waitForTimeout(800)
    await page.screenshot({ path: '/tmp/kow-phone-shots/title-movie-390.png' })
  }
  await page.goto(appUrl('/admin/library'))
  await expect(page.locator('.library-card-header').first()).toBeVisible()
  await page.waitForTimeout(500)
  await page.screenshot({ path: '/tmp/kow-phone-shots/admin-library-rows-390.png' })
  await page.context().close()
})
