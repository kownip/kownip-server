// Feature map: features/ultrawide.md. At 21:9 and wider, Home's hero and a title's hero are the page's backdrop, edge to
// edge: a soft blurred copy of the art on the left, the sharp art on the right. The journey walks a user's path (Home,
// open a title, scroll, the More menu, a title from "More from", Back) and checks what the screen shows at each stop.
// Run: node <skill>/bin/verify-kownip.mjs drive ultrawide            (Chrome)
//      node <skill>/bin/verify-kownip.mjs drive ultrawide --webkit   (Playwright's WebKit)
// Neither draws the Safari-only bugs (seams, black squares, art gone after a scroll): features/ultrawide.md has the
// Safari pass, which scores real Safari screenshots with the same checks (bin/pixels.mjs).

import { measure } from '../bin/pixels.mjs'

const TITLE = 'Avengers: Endgame'
const SIZES = [{ width: 2560, height: 1080 }, { width: 3440, height: 1440 }]

export default async function ({ open, app, expect, step, evidence, saveJson, webkit }) {
  const engine = webkit ? 'webkit' : 'chrome'
  for (const viewport of SIZES) {
    const size = `${viewport.width}x${viewport.height}`
    const page = await open('viewer', { viewport })
    /** Shoots the viewport and measures it in the page (`measure`). */
    const look = async (jobs) => page.evaluate(([src, png, j]) => (0, eval)(`(${src})`)(png, j), [measure.toString(), (await page.screenshot()).toString('base64'), jobs])
    const box = (loc) => loc.boundingBox()

    // uw-home: Home's hero is the page backdrop, as wide as the window, and its soft layer is the pre-blurred picture.
    await page.goto(app('/'))
    const homeHero = page.locator('.hm-main > .hero').first()
    await expect(homeHero).toBeVisible()
    await expect.poll(() => page.locator('.hm-main > .hero .hero-fill > :is(.hero-wide-blur, .hero-safari-layer:not(.is-entering) .hero-wide-blur)').first()
      .evaluate((el) => getComputedStyle(el).backgroundImage.startsWith('url("data:')), { timeout: 15_000 }).toBe(true)
    const homeBox = await box(homeHero)
    expect(Math.round(homeBox.width)).toBe(viewport.width)
    await page.waitForTimeout(800) // the hero's fade-in (--dur-slow): a screenshot inside it measures the fade, not the blur
    await evidence(page, `uw-home-${size}`)
    // The soft backdrop left of the sharp art, above the text, has no hard column (a tiled soft picture has many).
    const homePicture = await box(page.locator('.hm-main > .hero .hero-fill .hero-picture').filter({ visible: true }).first())
    const homeCopyTop = (await box(page.locator('.hm-main > .hero .hero-copy > *').first())).y
    // Below the header bar, which floats over the hero (its logo is a hard edge, not a seam of the backdrop).
    const barBottom = ((await box(page.getByRole('banner').first())) ?? { y: 0, height: 0 })
    const top = Math.max(homeBox.y + 20, barBottom.y + barBottom.height + 20)
    const homeBlur = { x: 0, y: top, width: Math.max(0, homePicture.x - 40), height: Math.max(0, homeCopyTop - top - 20) }
    expect(homeBlur.width * homeBlur.height).toBeGreaterThan(40_000)
    const home = await look([['blur', 'edges', homeBlur]])
    step(`uw-home ${size}: ${JSON.stringify(home)}`)
    expect(home.blur.worst, `a hard column at x=${home.blur.at} in Home's blurred backdrop`).toBeLessThan(Math.max(1.5, home.blur.typical * 6))

    // uw-open: a card on Home opens the title.
    const card = page.getByRole('button', { name: new RegExp(`^${TITLE.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`) }).first()
    // Home draws its lower shelves as they come into view: scroll down as a user does until the card is there.
    for (let i = 0; i < 30 && !(await card.count()); i++) { await page.mouse.wheel(0, 600); await page.waitForTimeout(250) }
    await card.scrollIntoViewIfNeeded()
    await card.click({ position: { x: 16, y: 16 } }) // a corner of the poster: its centre holds the Play disc
    const hero = page.locator('.td .hero')
    await expect(hero).toBeVisible()
    await expect(page.getByRole('button', { name: 'Play' })).toBeVisible()
    await expect(page).toHaveURL(/#\/title\//)
    step(`uw-open ${size}: ${page.url()}`)

    // uw-layout: the title's hero runs edge to edge with no card corners, and the soft layer is the pre-blurred picture
    // (no CSS blur filter, which Safari draws tile by tile).
    const wide = page.locator('.td .hero-fill > .hero-wide-blur')
    await expect.poll(() => wide.evaluate((el) => ({ data: getComputedStyle(el).backgroundImage.startsWith('url("data:'), filter: getComputedStyle(el).filter })), { timeout: 15_000 })
      .toEqual({ data: true, filter: 'none' })
    const heroBox = await box(hero)
    expect(Math.round(heroBox.width)).toBe(viewport.width)
    expect(await hero.evaluate((el) => getComputedStyle(el).borderRadius)).toBe('0px')
    // The page's body is at most 2200px wide (--page-w) and centred: the hero's text and the sections share its left edge.
    const bodyLeft = (viewport.width - 2200) / 2
    for (const part of ['.td .hero-copy h1', '.td-sec h2', '.td-sec .hm-row > .hm-card']) {
      const loc = page.locator(part).first()
      if (await loc.count()) expect(Math.round((await box(loc)).x), part).toBe(bodyLeft)
    }
    await page.waitForTimeout(800) // the fill's fade-in
    await evidence(page, `uw-layout-${size}`)

    // uw-seams: the blurred backdrop has no hard column. The area is left of the sharp art and above the title art.
    const picture = await box(page.locator('.td .hero-fill > .hero-picture'))
    const copyTop = (await box(page.locator('.td .hero-copy h1'))).y
    const blurArea = { x: 0, y: heroBox.y + 60, width: Math.max(0, picture.x - 40), height: Math.max(0, copyTop - heroBox.y - 80) }
    expect(blurArea.width * blurArea.height).toBeGreaterThan(40_000)
    let m = await look([['blur', 'edges', blurArea]])
    step(`uw-seams ${size}: ${JSON.stringify(m)}`)
    expect(m.blur.worst, `a hard column at x=${m.blur.at} in the blurred backdrop`).toBeLessThan(Math.max(1.5, m.blur.typical * 6))

    // uw-glass: hover the glass buttons over the backdrop, then leave them; no black square stays behind a button.
    const buttons = { back: hero.getByRole('button', { name: 'Back', exact: true }), more: hero.getByRole('button', { name: 'More Actions', exact: true }), watched: hero.getByRole('button', { name: 'Set Watched', exact: true }) }
    for (const b of Object.values(buttons)) await b.hover()
    await page.mouse.move(viewport.width / 2, heroBox.y + 40)
    await page.waitForTimeout(400)
    const jobs = []
    for (const [name, b] of Object.entries(buttons)) jobs.push([name, 'corners', await box(b)])
    m = await look(jobs)
    step(`uw-glass ${size}: ${JSON.stringify(m)}`)
    await evidence(page, `uw-glass-${size}`)
    for (const [name, gap] of Object.entries(m)) expect(gap, `the ${name} button's corner is darker than the page around it`).toBeLessThan(25)

    // uw-menu: the More menu opens over the backdrop and closes with Escape.
    await buttons.more.click()
    const menu = page.getByRole('menu', { name: 'More Actions' })
    await expect(menu).toBeVisible()
    await evidence(page, `uw-menu-${size}`)
    await page.keyboard.press('Escape')
    await expect(menu).toBeHidden()

    // uw-scroll: the page scrolls with the wheel, and the art is still drawn after the scroll (it vanished in Safari
    // when the soft layer was put on its own compositing layer).
    // A page shorter than the window (a movie at 3440x1440) has nothing to scroll: that size checks the art only.
    const room = await page.evaluate(() => document.documentElement.scrollHeight - innerHeight)
    const before = await page.evaluate(() => scrollY)
    await page.mouse.move(viewport.width / 2, viewport.height / 2)
    await page.mouse.wheel(0, 300)
    if (room > 100) await expect.poll(() => page.evaluate(() => scrollY)).toBeGreaterThan(before + 100)
    else step(`uw-scroll ${size}: the page is ${room}px taller than the window, nothing to scroll`)
    await page.waitForTimeout(300)
    const pic = await box(page.locator('.td .hero-fill > .hero-picture'))
    const header = await box(page.locator('.hm-bar').first())
    const shown = { x: pic.x + pic.width * 0.4, y: header.y + header.height + 20, width: pic.width * 0.5, height: Math.min(300, pic.y + pic.height - header.y - header.height - 60) }
    expect(shown.height).toBeGreaterThan(80)
    m = await look([['art', 'mean', shown]])
    step(`uw-scroll ${size}: scrollY=${await page.evaluate(() => scrollY)} ${JSON.stringify(m)}`)
    await evidence(page, `uw-scroll-${size}`)
    expect(m.art, 'the art is not drawn after the scroll').toBeGreaterThan(25)

    // uw-more: a card in "More from <library>" opens that title, and Back returns to this one.
    const moreSection = page.getByRole('region', { name: 'More From the Library' })
    if (await moreSection.count()) {
      const first = moreSection.getByRole('button').first()
      const name = await first.locator('.hm-t').innerText() // the button's own text starts with the poster's badges
      await first.scrollIntoViewIfNeeded()
      await first.click()
      await expect(page.locator('.td .hero')).toHaveAttribute('aria-label', name)
      step(`uw-more ${size}: opened ${name}`)
      await page.locator('.td .hero').getByRole('button', { name: 'Back', exact: true }).click()
      await expect(page.locator('.td .hero')).toHaveAttribute('aria-label', TITLE)
    } else step(`uw-more ${size}: not verified, the title has no "More from" row`)
    await saveJson(`uw-${size}-${engine}`, { size, engine, url: page.url() })
    await page.context().close()
  }
}
