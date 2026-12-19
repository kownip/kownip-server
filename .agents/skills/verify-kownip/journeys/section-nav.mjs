// The page selector of Requests, Downloads and Jobs on a phone: underlined tabs, as on Insights, and a tap opens the page.
// Run: node <skill>/bin/verify-kownip.mjs drive section-nav --phone
const SECTIONS = [['Requests', '/admin/requests'], ['Queue', '/admin/download'], ['Jobs', '/admin/jobs']]

export default async function sectionNav({ open, app, expect, step, evidence }) {
  const page = await open('admin', { phone: true })
  // A copy of the data can hold a live Watch Party; its invite covers the tabs. Close it, as a person would.
  const invite = page.locator('.wp-mob-notice')
  await page.addLocatorHandler(invite, () => invite.getByRole('button').filter({ hasNotText: 'Join' }).first().click())
  for (const [first, route] of SECTIONS) {
    step(`sn-${first.toLowerCase()}: each page of ${route} opens from its tab`)
    await page.goto(app(route))
    const list = page.getByRole('tablist', { name: `${first} pages` })
    await expect(list).toBeVisible()
    const names = await list.getByRole('tab').allTextContents()
    for (const name of names) {
      await list.getByRole('tab', { name, exact: true }).click()
      const tab = list.getByRole('tab', { name, exact: true, selected: true })
      await expect(tab).toBeInViewport({ ratio: 1 })
      await page.waitForTimeout(700)
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
      await evidence(page, `sn-${first}-${name}`.toLowerCase().replace(/\s+/g, '-'))
    }
  }
}
