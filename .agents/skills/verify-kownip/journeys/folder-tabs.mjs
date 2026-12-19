// The Player page's folder tabs on a phone: each tab open, as one outlined shape with its panel. A wide screen keeps
// the glass strip.
// Run: node <skill>/bin/verify-kownip.mjs drive folder-tabs [--phone]
export default async function folderTabs({ page, app, expect, step, evidence, phone }) {
  for (const name of ['Video', 'Audio', 'Subtitles']) {
    step(`ft-${name.toLowerCase()}: ${name} opens`)
    if (name === 'Video') await page.goto(app('/preferences/player'))
    else await page.getByRole('tab', { name }).click()
    await expect(page.getByRole('tab', { name, selected: true })).toBeVisible()
    await page.waitForLoadState('networkidle')
    await page.waitForTimeout(900)
    await expect(page.locator('.kow-folder-shape g[data-open]')).toHaveCount(phone ? 1 : 0)
    if (phone) {
      // The outline ends where the panel ends, and the page does not scroll sideways.
      const [gap, fits] = await page.evaluate(() => {
        const path = document.querySelector('.kow-folder-shape g[data-open] path').getBoundingClientRect()
        const block = document.querySelector('.kow-folder').getBoundingClientRect()
        return [Math.abs(path.bottom - block.bottom), document.documentElement.scrollWidth <= innerWidth]
      })
      expect(gap).toBeLessThan(1.5)
      expect(fits).toBe(true)
    }
    await evidence(page, `ft-${name.toLowerCase()}`)
  }
}
