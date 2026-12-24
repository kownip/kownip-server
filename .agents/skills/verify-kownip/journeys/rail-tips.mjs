// Feature map: features/rail-tips.md. The collapsed side rail shows the name of each item whole, at every window height, for the
// pointer and for the keyboard, also while its list scrolls.
// Run: node <skill>/bin/verify-kownip.mjs drive rail-tips   (after `launch --fresh`)
export default async function railTips({ open, app, expect, step, evidence }) {
  const tip = (p) => p.locator('.side-rail-tip')
  const items = (p) => p.locator('.side-rail-list a[data-rail-tip], .side-rail-toggle')
  /** The tip says `text`, is beside `item`, and each of its (round) corners is drawn: in the window, and not cut off by a box around it. */
  const whole = async (p, item, text) => {
    await expect(tip(p)).toHaveText(text)
    await expect(tip(p)).toHaveCSS('opacity', '1')
    const seen = await tip(p).evaluate((el, target) => {
      const t = el.getBoundingClientRect(), i = target.getBoundingClientRect()
      const cut = []
      for (let box = el.parentElement; box; box = box.parentElement) if (getComputedStyle(box).maskImage !== 'none') cut.push(box.className)
      // A fixed box ignores the overflow around it, unless a box around it holds it. The hit test sees both.
      el.style.pointerEvents = 'auto'
      const hits = [[t.left + 4, t.top + 4], [t.right - 4, t.top + 4], [t.left + 4, t.bottom - 4], [t.right - 4, t.bottom - 4]].map(([x, y]) => el.contains(document.elementFromPoint(x, y)))
      el.style.pointerEvents = ''
      return { cut, hits, beside: t.left >= i.right, level: Math.abs((t.top + t.bottom) / 2 - (i.top + i.bottom) / 2) }
    }, await item.elementHandle())
    expect(seen, `the tip "${text}"`).toEqual({ cut: [], hits: [true, true, true, true], beside: true, level: expect.any(Number) })
    expect(seen.level).toBeLessThan(1.5)
  }
  const every = async (p) => {
    const n = await items(p).count()
    expect(n).toBeGreaterThan(3)
    for (let i = 0; i < n; i++) {
      const item = items(p).nth(i)
      await item.scrollIntoViewIfNeeded()
      await item.hover()
      await whole(p, item, await item.getAttribute('data-rail-tip'))
    }
    return n
  }
  for (const [who, route, name] of [['viewer', '/search', 'app'], ['admin', '/admin', 'portal']]) {
    for (const [width, height] of [[1400, 900], [1400, 420], [3440, 1440]]) {
      const p = await open(who, { viewport: { width, height } })
      await p.addInitScript(() => localStorage.setItem('kow.rail', 'closed'))
      await p.goto(app(route))
      await p.reload()
      await expect(p.locator('.side-rail-toggle')).toHaveAttribute('aria-expanded', 'false')
      step(`rt-${name}-${width}x${height}: ${await every(p)} items, each with a whole tip`)
      const second = items(p).nth(2)
      await second.scrollIntoViewIfNeeded()
      await second.hover()
      await whole(p, second, await second.getAttribute('data-rail-tip'))
      await evidence(p, `rail-tip-${name}-${width}x${height}`)
      await p.mouse.move(width / 2, height / 2)
      await expect(tip(p)).toHaveCSS('opacity', '0')
      await p.context().close()
    }
  }

  step('rt-keyboard: in a low portal the arrow keys scroll the list, and the tip goes with the focused item')
  const p = await open('admin', { viewport: { width: 1400, height: 420 } })
  await p.addInitScript(() => localStorage.setItem('kow.rail', 'closed'))
  await p.goto(app('/admin'))
  await p.reload()
  const list = p.locator('.side-rail-list')
  expect(await list.evaluate((l) => l.scrollHeight > l.clientHeight), 'the list scrolls').toBe(true)
  await list.locator('a[data-to][data-rail-tip]').first().focus()
  const n = await list.locator('a[data-to][data-rail-tip]').count()
  for (let i = 0; i < n - 1; i++) await p.keyboard.press('ArrowDown')
  const last = list.locator('a[data-to][data-rail-tip]').last()
  await expect(last).toBeFocused()
  expect(await list.evaluate((l) => l.scrollTop)).toBeGreaterThan(0)
  await expect.poll(() => tip(p).evaluate((el) => el.getBoundingClientRect().top)).toBeGreaterThan(0)
  await whole(p, last, await last.getAttribute('data-rail-tip'))
  await evidence(p, 'rail-tip-keyboard')

  step('rt-toggle: a click on the toggle collapses the rail, and the tip of the toggle comes at its new place')
  await p.locator('.side-rail-toggle').click()
  await expect(p.locator('.side-rail-toggle')).toHaveAttribute('aria-expanded', 'true')
  await expect(tip(p)).toHaveCount(0)
  // On the icon: the button is narrower after it, and the pointer must still be on it.
  await p.locator('.side-rail-toggle').click({ position: { x: 20, y: 20 } })
  await expect(tip(p)).toHaveText('Expand sidebar')
  await expect.poll(async () => (await tip(p).boundingBox()).x).toBeLessThan(120)
  await whole(p, p.locator('.side-rail-toggle'), 'Expand sidebar')
}
