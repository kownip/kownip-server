// The open tab slides to a new choice on a phone: the folder of a settings page (labels and icons) and the line of the
// page tabs, also when the tab opens another page. It stands still under Reduce motion.
// Run: node <skill>/bin/verify-kownip.mjs drive tabs-slide --phone
const CASES = [
  ['folder-labels', '/preferences/player', '.kow-folder-fill', ['Audio', 'Subtitles', 'Video']],
  ['folder-icons', '/admin/library/settings/defaults', '.kow-folder-fill', null],
  ['line-insights', '/admin/insights', '.line-tabs-line', null],
  ['line-requests', '/admin/requests', '.line-tabs-line', null],
  ['line-downloads', '/admin/download', '.line-tabs-line', null],
]

/** Records where the mark is on each frame until it has rested for 12 frames. The tab of a folder is read from its path. */
const watch = (page, selector) => page.evaluate((sel) => {
  const at = () => {
    if (sel === '.kow-folder-fill') return document.querySelector(sel)?.getAttribute('d').match(/V16\.5 A16,16 0 0 1 ([\d.]+)/)?.[1] - 16
    const el = document.querySelector(`[aria-selected="true"] > ${sel}`)
    return el ? el.getBoundingClientRect().left + el.closest('[role="tablist"]').scrollLeft : NaN
  }
  window.slideLog = []
  window.slideDone = new Promise((done) => {
    const end = performance.now() + 1400
    const frame = () => { window.slideLog.push(Math.round(at() * 10) / 10); performance.now() < end ? requestAnimationFrame(frame) : done() }
    frame()
  })
}, selector)
const places = async (page) => { await page.evaluate(() => window.slideDone); return [...new Set(await page.evaluate(() => window.slideLog.filter(Number.isFinite)))] }

export default async function tabsSlide({ open, app, expect, step, evidence }) {
  const page = await open('admin', { phone: true })
  const invite = page.locator('.wp-mob-notice')
  await page.addLocatorHandler(invite, () => invite.getByRole('button').filter({ hasNotText: 'Join' }).first().click())
  for (const [name, route, mark, only] of CASES) {
    step(`ts-${name}: the mark slides on ${route}`)
    await page.goto(app(route))
    const list = page.getByRole('tablist').filter({ has: page.locator('[role="tab"]') }).first()
    await expect(list).toBeVisible()
    await page.waitForLoadState('networkidle')
    await page.waitForTimeout(800)
    const count = await list.getByRole('tab').count()
    const order = only ? only.map((n) => list.getByRole('tab', { name: n })) : [1, count - 1, 0].map((i) => list.getByRole('tab').nth(i))
    for (const tab of order) {
      await watch(page, mark)
      await tab.click({ timeout: 5000 })
      const seen = await places(page)
      console.log(`  ${name}: ${seen.length} places, ${seen.slice(0, 12).join(' ')} … ${seen.at(-1)}`)
      expect(seen.length).toBeGreaterThan(6)
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
    }
    await evidence(page, `ts-${name}`)
  }
  step('ts-reduced: under Reduce motion the mark is in its place at once')
  await page.emulateMedia({ reducedMotion: 'reduce' })
  for (const [name, route, mark] of [CASES[0], CASES[2]]) {
    await page.goto(app(route))
    const list = page.getByRole('tablist').first()
    await expect(list).toBeVisible()
    await page.waitForTimeout(800)
    await watch(page, mark)
    await list.getByRole('tab').nth(1).click()
    const seen = await places(page)
    console.log(`  reduced ${name}: ${seen.join(' ')}`)
    expect(seen.length).toBeLessThanOrEqual(2)
  }
}
