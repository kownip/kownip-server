// Feature map: features/home-layout.md. The wide Home page: the side margin on ultrawide, the hero art behind the
// header bar, and cards, clear art and hero text that grow with the window, also after many resizes.
// Run: node <skill>/bin/verify-kownip.mjs drive home-layout
/** Window, expected card scale (--card-px: 1 up to 1600x900, then min(w/1600, h/900), at most 2), expected side margin
    of the page (the body is at most 2200px wide, --page-w, and centred), expected --hero-scale (60% of the card scale's growth, at most 1.2: cardSize.ts heroScale). The header
    bar keeps 24px (--pad) at every size, so on ultrawide it is wider than the page. */
const SIZES = [
  ['desktop', 1440, 900, 1, 24, 1],
  ['fullhd', 1920, 1080, 1.2, 24, 1.12],
  ['ultrawide', 3440, 1440, 1.6, 620, 1.2], // (3440 - 2200) / 2
]
const POSTER = 168 // a medium Home poster at scale 1 (cardSize.ts)

/** What the page draws now. Run in the page. */
const read = () => {
  const box = (q) => { const b = document.querySelector(q)?.getBoundingClientRect(); return b && { l: Math.round(b.left), t: Math.round(b.top), w: Math.round(b.width), h: Math.round(b.height) } }
  const card = document.querySelector('.hm-row .hm-card')
  return {
    bar: box('.hm-bar'), hero: box('.hm-main > .hero'), title: box('.hm-hero-title'), play: box('.hm-main [data-hero-play]'),
    shelf: box('.hm-shelf h2'), card: card && +card.getBoundingClientRect().width.toFixed(1), sizes: card?.querySelector('img')?.sizes,
    scale: getComputedStyle(document.documentElement).getPropertyValue('--hero-scale'), scrollWidth: document.documentElement.scrollWidth, width: innerWidth,
  }
}

export default async function homeLayout({ page, app, expect, step, evidence, saveJson }) {
  const errors = []
  page.on('pageerror', (e) => errors.push(String(e).split('\n')[0]))
  // The one-time "/" tip may cover the hero on a new profile. Mark it seen; search-pane checks the tip.
  await page.addInitScript(() => localStorage.setItem('kow.tip.slash', '1'))
  const load = async (p, w, h) => {
    await p.setViewportSize({ width: w, height: h })
    await p.goto(app('/'))
    await p.locator('.hm-main > .hero .hm-hero-title').waitFor({ timeout: 30000 })
    await p.waitForTimeout(800) // the hero's fade-in and the first shelf's measured height (--shelf-h)
    return p.evaluate(read)
  }

  const fresh = {}
  for (const [label, w, h, scale, margin, hero] of SIZES) {
    step(`home-${label}: ${w}x${h}: margin ${margin}px, hero from the window's top, cards ${POSTER * scale}px`)
    const m = await load(page, w, h)
    saveJson(`home-${label}`, m)
    fresh[label] = m
    expect(m.bar.l).toBe(24) // home-margin
    expect(m.bar.w).toBe(w - 48)
    expect(m.shelf.l).toBe(margin)
    expect(m.hero.t).toBe(0) // home-under-bar: the art runs up behind the header bar
    expect(m.hero.l).toBe(0)
    expect(m.hero.w).toBe(w)
    expect(m.bar.t).toBeGreaterThan(0)
    expect(m.card).toBeCloseTo(POSTER * scale, 0) // home-scale
    expect(parseFloat(m.sizes)).toBeCloseTo(m.card, 0) // the image is asked at the drawn width
    expect(parseFloat(m.scale)).toBeCloseTo(hero, 2) // home-scale: the hero's text, buttons and clear art
    expect(m.scrollWidth).toBe(w)
    await evidence(page, `home-${label}`)
  }
  // The clear art and the Play button grow with the hero scale (home-scale), 1.2 at most: compare with the 1440 desktop.
  expect(fresh.ultrawide.play.h / fresh.desktop.play.h).toBeCloseTo(1.2, 1)
  expect(fresh.ultrawide.title.h / fresh.desktop.title.h).toBeCloseTo(1.2, 1)

  step('home-resize: after 60 fast random resizes the page is the same as a fresh load at each size')
  let seed = 7
  const rnd = (n) => { seed = (seed * 16807) % 2147483647; return seed % n }
  for (let round = 0; round < 3; round++) {
    for (let i = 0; i < 20; i++) { await page.setViewportSize({ width: 380 + rnd(3100), height: 600 + rnd(900) }); await page.waitForTimeout(15 + rnd(40)) }
    const [label, w, h] = SIZES[round]
    await page.setViewportSize({ width: w, height: h })
    await page.waitForTimeout(900)
    const after = await page.evaluate(read)
    step(`home-resize: round ${round} at ${label}: ${JSON.stringify({ card: after.card, shelf: after.shelf, hero: after.hero, play: after.play })}`)
    // The hero carousel moves on while the window is at phone size, so the featured title may differ from the fresh
    // load: its clear art, its Play label and, when its text is tall, the hero's height. Compare what no title changes.
    for (const key of ['bar', 'card', 'sizes', 'scale', 'scrollWidth']) expect(after[key], key).toEqual(fresh[label][key])
    expect([after.hero.t, after.hero.l, after.hero.w, after.shelf.l, after.play.h]).toEqual([0, 0, w, fresh[label].shelf.l, fresh[label].play.h])
    expect(after.title.w).toBeGreaterThan(0)
  }
  await evidence(page, 'home-resize')

  step('home-nav-capsule: in a scaled bar only the button of the current page shows its glass, inside its own box')
  await page.setViewportSize({ width: 3440, height: 1440 })
  for (const name of ['Browse libraries', 'Calendar', 'Home']) {
    await page.locator('.hm-nav').getByRole('button', { name, exact: true }).click()
    await expect(page.locator('.hm-nav [aria-current="page"]')).toHaveAttribute('aria-label', name)
    // Each button draws its own glass (::before). Poll, because the glass fades in and out.
    await expect.poll(() => page.evaluate(() => [...document.querySelectorAll('.hm-nav .hm-nav-btn')].flatMap((button) => {
      const glass = getComputedStyle(button, '::before')
      if (glass.opacity === '0') return []
      const fits = [glass.left, glass.top, glass.right, glass.bottom].every((edge) => edge === '0px')
      return [`${button.getAttribute('aria-label')} ${glass.opacity}${fits ? '' : ' outside its button'}`]
    })), { message: `the glass is on ${name}` }).toEqual([`${name} 1`])
  }
  expect(errors).toEqual([])
}
