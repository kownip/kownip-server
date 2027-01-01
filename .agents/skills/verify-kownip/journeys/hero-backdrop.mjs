// Feature map: features/home-layout.md (home-backdrop). The blurred backdrop of Home's hero stays one stretched picture
// when the hero goes to the next title and back. Run: node <skill>/bin/verify-kownip.mjs drive hero-backdrop
/** How the current title's wide layer is drawn (the last one that shows; the title before it can stay, faded out). Run in the page. */
const read = () => {
  const layers = [...document.querySelectorAll('.hm-main > .hero > .hero-fill .hero-wide-blur')].filter((el) => el.checkVisibility() && !el.closest('.hero-outgoing'))
  const s = layers.length ? getComputedStyle(layers.at(-1)) : undefined
  return s && { soft: s.backgroundImage.startsWith('url("data:'), repeat: s.backgroundRepeat, size: s.backgroundSize, picture: s.backgroundImage.length }
}

export default async function heroBackdrop({ page, app, expect, step, evidence, saveJson }) {
  await page.addInitScript(() => localStorage.setItem('kow.tip.slash', '1')) // the one-time "/" tip may cover the hero
  await page.setViewportSize({ width: 1080, height: 1674 })
  await page.goto(app('/'))
  const title = page.locator('.hm-main > .hero .hm-hero-title')
  await title.waitFor({ timeout: 30000 })
  // The fault needs the soft picture of both titles, so wait for it at each stop.
  const check = async (label) => {
    await expect.poll(async () => (await page.evaluate(read))?.soft, { timeout: 8000 }).toBe(true)
    await page.waitForTimeout(600) // the fade between two titles
    const layer = await page.evaluate(read)
    saveJson(label, layer)
    await evidence(page, label)
    expect(layer.repeat, `${label}: the backdrop is one picture, not tiles`).toBe('no-repeat')
  }
  step('home-backdrop: the first title')
  await check('first')
  step('home-backdrop: the next title')
  await page.locator('.hm-main > .hero .hero-next:not(.hero-previous)').click()
  await check('next')
  step('home-backdrop: back to the first title')
  await page.locator('.hm-main > .hero .hero-previous').click()
  await check('back')
}
