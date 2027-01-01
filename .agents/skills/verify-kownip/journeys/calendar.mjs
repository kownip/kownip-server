// Feature map: features/calendar.md. A user adds series to the calendar and sees when their episodes air: the nav
// button, the empty page, Add shows, month, week and list, the title page's button, and the switch in Preferences.
// Run: node <skill>/bin/verify-kownip.mjs drive calendar
//      node <skill>/bin/verify-kownip.mjs drive calendar --phone
// The browser's clock stands still at NOON, and the run's own copy of the database gets air dates around that day, so
// the journey does not depend on the day it runs or on what airs this week.

import { createRequire } from 'node:module'
import { join } from 'node:path'

const { DatabaseSync } = createRequire(import.meta.url)('node:sqlite')

/** A Wednesday in the middle of a month. */
const TODAY = '2027-03-10'
const NOON = new Date(2027, 2, 10, 12)
const day = (offset) => new Date(Date.UTC(2027, 2, 10 + offset)).toISOString().slice(0, 10)

const LONG = "Magic Repo Man: Dumped by My Party, I'll Cash In with a Cute Support Fairy to Become the Strongest!"
/** Series and the day offsets on which their episodes air, from season 1 episode 1 up. A repeated offset is a drop of several episodes. */
const PLAN = {
  [LONG]: [-7, 0, 7, 14],
  'Alice in Borderland': Array(8).fill(1),
  'Dan Da Dan': [-5, 2, 9],
  'Alchemy of Souls': [2],
  'Abbott Elementary': [2, 12],
  'Derry Girls': [2],
  'The Apothecary Diaries': [2],
  Hacks: [40],
}
const ADDED = Object.keys(PLAN)

/** Writes PLAN into the run's private copy. Every other air date goes, so nothing else airs near TODAY. */
function seed(root) {
  const db = new DatabaseSync(join(root, 'data', 'moss.db'), { timeout: 10_000 })
  try {
    db.exec('BEGIN IMMEDIATE')
    db.exec(`UPDATE episodes SET air_date = '2020-01-01'`)
    for (const [title, offsets] of Object.entries(PLAN)) {
      const rows = db.prepare(`SELECT e.id FROM episodes e JOIN seasons n ON n.id = e.season_id JOIN series s ON s.id = e.series_id
        WHERE s.title = ? AND n.number > 0 ORDER BY n.number, e.number LIMIT ?`).all(title, offsets.length)
      if (rows.length !== offsets.length) throw new Error(`${title}: ${rows.length} episodes in the copy, the journey needs ${offsets.length}`)
      rows.forEach((row, i) => db.prepare('UPDATE episodes SET air_date = ? WHERE id = ?').run(day(offsets[i]), row.id))
    }
    db.exec('DELETE FROM calendar_series')
    db.exec(`DELETE FROM user_preferences WHERE key = 'calendar'`)
    db.exec('COMMIT')
  } finally { db.close() }
}

/** What overflows, overlaps or is cut without an ellipsis in the calendar. Empty when the layout is sound. */
const layoutFaults = (page) => page.evaluate(() => {
  const faults = []
  const root = document.documentElement
  if (root.scrollWidth > innerWidth + 1) faults.push(`the page scrolls sideways: ${root.scrollWidth} > ${innerWidth}`)
  const shown = (el) => el.checkVisibility({ opacityProperty: true, visibilityProperty: true }) && el.getClientRects().length > 0
  /** Text for screen readers only: a 1px box that cuts its text on purpose. */
  const srOnly = (el) => el.clientWidth <= 1 && el.clientHeight <= 1
  const name = (el) => `${el.className || el.tagName} "${(el.textContent ?? '').trim().slice(0, 40)}"`
  /** In a strip that scrolls sideways (the season chips): its end is off the screen on purpose. */
  const inStrip = (el) => { for (let p = el.parentElement; p; p = p.parentElement) if (['auto', 'scroll'].includes(getComputedStyle(p).overflowX) && p.scrollWidth > p.clientWidth + 1) return true; return false }
  for (const el of document.querySelectorAll('main *')) {
    if (!shown(el) || srOnly(el)) continue
    const r = el.getBoundingClientRect()
    if (r.width && (r.left < -1 || r.right > innerWidth + 1) && !el.closest('[aria-hidden="true"]') && !inStrip(el)) faults.push(`outside the window: ${name(el)}`)
    const text = [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim())
    const style = getComputedStyle(el)
    if (text && style.overflowX !== 'visible' && el.scrollWidth > el.clientWidth + 1 && style.textOverflow !== 'ellipsis' && style.webkitLineClamp === 'none') faults.push(`cut without an ellipsis: ${name(el)}`)
    if (text && el.scrollHeight > el.clientHeight * 1.5 && style.overflowY !== 'visible' && style.webkitLineClamp === 'none' && el.clientHeight > 0) faults.push(`cut at the foot: ${name(el)}`)
  }
  // Two pieces of text must not sit on each other.
  const boxes = []
  const walker = document.createTreeWalker(document.querySelector('main'), NodeFilter.SHOW_TEXT)
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    if (!n.textContent.trim() || !shown(n.parentElement) || n.parentElement.closest('[aria-hidden="true"]')) continue
    const range = document.createRange()
    range.selectNodeContents(n)
    let r = range.getBoundingClientRect()
    let box = { l: r.left, t: r.top, r: r.right, b: r.bottom }
    // Clip to the ancestors that cut the text (an ellipsis, a scrolled list).
    for (let p = n.parentElement; p && p !== document.body; p = p.parentElement) {
      const s = getComputedStyle(p)
      if (s.overflowX === 'visible' && s.overflowY === 'visible') continue
      const c = p.getBoundingClientRect()
      box = { l: Math.max(box.l, c.left), t: Math.max(box.t, c.top), r: Math.min(box.r, c.right), b: Math.min(box.b, c.bottom) }
    }
    if (box.r - box.l > 1 && box.b - box.t > 1) boxes.push({ ...box, text: n.textContent.trim().slice(0, 30) })
  }
  for (let i = 0; i < boxes.length; i++) for (let j = i + 1; j < boxes.length; j++) {
    const a = boxes[i], b = boxes[j]
    const w = Math.min(a.r, b.r) - Math.max(a.l, b.l), h = Math.min(a.b, b.b) - Math.max(a.t, b.t)
    if (w > 2 && h > 4) faults.push(`text on text: "${a.text}" and "${b.text}" (${Math.round(w)}x${Math.round(h)})`)
  }
  return [...new Set(faults)].slice(0, 20)
})

export default async function (kit) {
  const { open, app, expect, step, evidence, saveJson, api, phone, state } = kit
  seed(state.root)
  const viewer = await api('viewer')
  const sound = async (page, label) => {
    await page.evaluate(() => Promise.all([...document.images].filter((i) => !i.complete && i.checkVisibility()).map((i) => new Promise((done) => { i.onload = i.onerror = done; setTimeout(done, 5000) }))))
    await page.mouse.move(2, 2) // no hover style in the picture
    await page.waitForTimeout(500) // the entrance motion ends: a screenshot inside it measures the fade
    await evidence(page, label)
    expect(await layoutFaults(page), label).toEqual([])
  }
  const start = async (opts) => {
    const page = await open('viewer', opts)
    await page.clock.setFixedTime(NOON)
    return page
  }
  await (phone ? onPhone : onDesktop)({ ...kit, viewer, sound, start })
  step('done')
}

async function onDesktop({ app, expect, step, evidence, saveJson, viewer, sound, start }) {
  let page = await start({ viewport: { width: 1400, height: 900 } })

  // cal-nav: the button is right of Search, and opens the calendar in one click.
  await page.goto(app('/'))
  const nav = page.getByRole('navigation', { name: 'Main' })
  const button = nav.getByRole('button', { name: 'Calendar' })
  await expect(button).toBeVisible()
  const search = await nav.getByRole('button', { name: 'Search' }).boundingBox()
  const at = await button.boundingBox()
  expect(at.x).toBeGreaterThanOrEqual(search.x + search.width - 1)
  expect(Math.abs(at.y - search.y)).toBeLessThan(2)
  await evidence(page, 'cal-nav')
  await button.click()
  await expect(page).toHaveURL(/#\/calendar/)
  await expect(button).toHaveAttribute('aria-current', 'page')

  // cal-empty: with no shows, what airs soon is one click from the calendar.
  const suggestion = page.getByRole('main').getByRole('button', { name: /^Add Alice in Borderland/ })
  await expect(suggestion).toBeVisible()
  await sound(page, 'cal-empty')
  const added = page.waitForResponse((r) => r.request().method() === 'PUT' && r.url().includes('/me/calendar/series/'))
  await suggestion.click()
  expect((await added).status()).toBe(204)

  // cal-add: Add shows searches the library, and stays open for the next one.
  await page.getByRole('button', { name: 'Add Shows' }).first().click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toBeVisible()
  await sound(page, 'cal-add')
  const field = dialog.getByRole('searchbox')
  for (const title of ADDED.filter((t) => t !== 'Alice in Borderland')) {
    await field.fill(title.slice(0, 30))
    const add = dialog.getByRole('button', { name: `Add ${title} to calendar` })
    await expect(add).toBeVisible()
    await add.click()
    await expect(dialog.getByRole('button', { name: `Remove ${title} from calendar` })).toBeVisible()
  }
  await sound(page, 'cal-add-search')
  await page.keyboard.press('Escape')
  if (await dialog.isVisible()) await page.keyboard.press('Escape') // the first Escape can clear the search field
  await expect(dialog).toBeHidden()
  const stored = await viewer.get(`/api/v1/me/calendar/series?from=${TODAY}`)
  await saveJson('cal-series', stored)
  expect(stored.items.map((s) => s.title).sort()).toEqual([...ADDED].sort())

  // cal-month: the month, a drop of eight episodes as one entry, and the day that holds more than fits.
  await expect(page.getByRole('heading', { level: 1, name: 'March 2027' })).toBeVisible()
  await expect(page.getByRole('main').getByText('E1–E8').first()).toBeVisible()
  await sound(page, 'cal-month')
  const more = page.getByRole('button', { name: /more/ }).filter({ hasText: /^\+\d+ more$/ }).first()
  await more.click()
  await expect(page.getByRole('main').or(page.locator('body')).getByText('The Apothecary Diaries').last()).toBeVisible()
  await sound(page, 'cal-day')
  await page.keyboard.press('Escape')

  // cal-step: next, back to today.
  await page.getByRole('button', { name: /^Next/ }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'April 2027' })).toBeVisible()
  await expect(page.getByRole('main').getByText('Hacks').first()).toBeVisible()
  await page.getByRole('button', { name: 'Today' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'March 2027' })).toBeVisible()

  // cal-views: week and list. The choice is the account's: it is there after a reload.
  for (const view of ['Week', 'List']) {
    const saved = page.waitForResponse((r) => r.request().method() === 'PUT' && r.url().includes('/me/preferences/calendar'))
    await viewControl(page, view).click()
    expect((await saved).ok()).toBe(true)
    await sound(page, `cal-${view.toLowerCase()}`)
  }
  await page.reload()
  await expect(page.getByRole('heading', { name: /^Tomorrow/ }).first()).toBeVisible()

  // cal-open: one click on an entry opens the title page.
  await page.getByRole('link', { name: /Alice in Borderland/ }).or(page.getByRole('button', { name: /^Alice in Borderland/ })).first().click()
  await expect(page).toHaveURL(/#\/title\//)
  // The page opens folded at the episode: the hero, with the calendar button, is one click away.
  await expect(page.getByRole('region', { name: 'Episodes' })).toBeVisible()
  await evidence(page, 'cal-open')
  await page.getByRole('button', { name: 'Expand Hero' }).click()
  const toggle = page.getByRole('button', { name: 'Remove From Calendar' }).first()
  await expect(toggle).toBeVisible()
  await sound(page, 'cal-title')

  // cal-title: the title page's button removes and adds.
  await toggle.click()
  await expect(page.getByRole('button', { name: 'Add to Calendar' }).first()).toBeVisible()
  await expect.poll(async () => (await viewer.get(`/api/v1/me/calendar/series?from=${TODAY}`)).items.length).toBe(ADDED.length - 1)
  await page.getByRole('button', { name: 'Add to Calendar' }).first().click()
  await expect(toggle).toBeVisible()
  await evidence(page, 'cal-title-added')

  // cal-prefs: the settings, then off. Off takes the button away everywhere, and the page says how to turn it on.
  await page.goto(app('/preferences/calendar'))
  await expect(page.getByRole('switch', { name: 'Show Calendar' })).toBeChecked()
  await sound(page, 'cal-prefs')
  await page.getByRole('switch', { name: 'Show Calendar' }).click()
  await expect(page.getByRole('switch', { name: 'Show Calendar' })).not.toBeChecked()
  await expect.poll(async () => (await viewer.get('/api/v1/me/preferences/calendar')).value.enabled).toBe(false)
  await page.goto(app('/'))
  await page.reload()
  await expect(nav.getByRole('button', { name: 'Search' })).toBeVisible()
  await expect(nav.getByRole('button', { name: 'Calendar' })).toHaveCount(0)
  await page.goto(app('/calendar'))
  await evidence(page, 'cal-off')
  await page.getByRole('button', { name: /Turn on/ }).click()
  await expect(nav.getByRole('button', { name: 'Calendar' })).toBeVisible()
  await page.context().close()

  // cal-wide: the body is centred and at most --page-w wide, at 1920 and ultrawide, in every view.
  for (const viewport of [{ width: 1024, height: 768 }, { width: 1920, height: 1080 }, { width: 3440, height: 1440 }]) {
    page = await start({ viewport })
    await page.goto(app('/calendar'))
    for (const view of ['Month', 'Week', 'List']) {
      await viewControl(page, view).click()
      await sound(page, `cal-${view.toLowerCase()}-${viewport.width}`)
      const body = await page.getByRole('main').evaluate((main) => {
        const r = [...main.querySelectorAll('*')].filter((el) => el.checkVisibility() && el.getBoundingClientRect().width > 0).map((el) => el.getBoundingClientRect())
        return { left: Math.min(...r.map((x) => x.left)), right: Math.max(...r.map((x) => x.right)) }
      })
      step(`cal-wide ${viewport.width} ${view}: ${JSON.stringify(body)}`)
      expect(body.right - body.left).toBeLessThanOrEqual(2201)
      expect(Math.abs(body.left - (viewport.width - body.right))).toBeLessThan(3)
    }
    await page.context().close()
  }
}

const viewControl = (page, name) => page.getByRole('radio', { name }).or(page.getByRole('button', { name, exact: true })).or(page.getByRole('tab', { name })).first()

async function onPhone({ app, expect, step, saveJson, viewer, sound, start }) {
  const page = await start()
  // cal-tab: the bottom bar holds the calendar.
  await page.goto(app('/'))
  const tab = page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'Calendar' })
  await expect(tab).toBeVisible()
  await tab.tap()
  await expect(page).toHaveURL(/#\/calendar/)
  await expect(tab).toHaveAttribute('aria-current', 'page')
  await sound(page, 'cal-empty')

  // cal-add
  await page.getByRole('button', { name: 'Add Shows' }).first().tap()
  const dialog = page.getByRole('dialog')
  await sound(page, 'cal-add')
  const field = dialog.getByRole('searchbox')
  for (const title of ADDED) {
    await field.fill(title.slice(0, 30))
    await dialog.getByRole('button', { name: `Add ${title} to calendar` }).tap()
    await expect(dialog.getByRole('button', { name: `Remove ${title} from calendar` })).toBeVisible()
  }
  await sound(page, 'cal-add-search')
  await dialog.getByRole('button', { name: 'Close' }).first().tap()
  await expect(dialog).toBeHidden()
  await saveJson('cal-series', await viewer.get(`/api/v1/me/calendar/series?from=${TODAY}`))

  // cal-month: the small month and the days from today on.
  await expect(page.getByText('March 2027').first()).toBeVisible()
  await expect(page.getByRole('heading', { name: /^Today/ })).toBeVisible()
  await sound(page, 'cal-month')

  // cal-pick: a day's button is a full touch target, and picks the day the list starts at.
  const friday = page.getByRole('button', { name: /March 12/ }).or(page.getByRole('gridcell', { name: /March 12/ })).first()
  const box = await friday.boundingBox()
  step(`cal-pick target ${Math.round(box.width)}x${Math.round(box.height)}`)
  expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44)
  await friday.tap()
  await expect(page.getByText('The Apothecary Diaries').first()).toBeVisible()
  await sound(page, 'cal-pick')
  await page.evaluate(() => scrollTo(0, document.documentElement.scrollHeight))
  await sound(page, 'cal-foot')

  // cal-title
  await page.getByRole('link', { name: /The Apothecary Diaries/ }).or(page.getByRole('button', { name: /^The Apothecary Diaries/ })).first().tap()
  await expect(page).toHaveURL(/#\/title\//)
  await expect(page.getByRole('button', { name: 'Remove From Calendar' }).first()).toBeVisible()
  await sound(page, 'cal-open')
  // The season chips stop below the sheet's close button.
  const close = await page.getByRole('dialog').getByRole('button', { name: 'Close' }).first().boundingBox()
  const chip = await page.getByRole('group', { name: 'Season' }).getByRole('button').first().boundingBox()
  expect(chip.y).toBeGreaterThanOrEqual(close.y + close.height - 1)
  await page.getByRole('button', { name: 'Remove From Calendar' }).first().scrollIntoViewIfNeeded()
  await sound(page, 'cal-title')

  // cal-prefs
  await page.goto(app('/preferences/calendar'))
  await expect(page.getByRole('switch', { name: 'Show Calendar' })).toBeChecked()
  await sound(page, 'cal-prefs')
  await page.getByRole('switch', { name: 'Show Calendar' }).tap()
  await page.goto(app('/'))
  await expect(page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'Library' })).toBeVisible()
  await expect(tab).toHaveCount(0)
}
