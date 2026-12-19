// Feature map: features/reduce-motion.md. Preferences → Appearance → Effects → Reduce motion: with it on, nothing
// slides, zooms or scales; only fades run. Each check also runs with it Off, as a control that the probe sees motion.
// Run: node <skill>/bin/verify-kownip.mjs drive reduce-motion            (desktop: rail glass, menus, hero, title page)
//      node <skill>/bin/verify-kownip.mjs drive reduce-motion --phone    (phone: hero swipe, title sheet drag)
/** What reduced motion still lets run: fades and colour changes. Anything else in the log is motion.
    `T` a CSS transition, `A` a CSS animation, `W` an Element.animate call, `V` a view transition. */
const FADE = /^(T (opacity|visibility|[\w-]*color|box-shadow|fill|stroke|filter|-webkit-backdrop-filter|backdrop-filter) |A (reduced-fade|reduced-fade-out|reduced-pulse|folder-skeleton-in) |W \[?\{"opacity":[^{}]*\}(,\{"opacity":[^{}]*\})*\]? )/

/** Runs in the page before the app. It only listens: it records each transition, animation, Element.animate and view
    transition that starts, and it never changes what the app does. */
function probe() {
  const log = []
  const name = (el) => (el?.tagName ? `${el.tagName.toLowerCase()}.${String(el.className?.baseVal ?? el.className).trim().split(/\s+/).slice(0, 2).join('.')}` : '?')
  document.addEventListener('transitionrun', (e) => log.push(`T ${e.propertyName} ${name(e.target)}${e.pseudoElement}`), true)
  document.addEventListener('animationstart', (e) => log.push(`A ${e.animationName} ${name(e.target)}${e.pseudoElement}`), true)
  const animate = Element.prototype.animate
  Element.prototype.animate = function (keyframes, options) { log.push(`W ${JSON.stringify(keyframes)} ${name(this)}`); return animate.call(this, keyframes, options) }
  if (document.startViewTransition) {
    const start = document.startViewTransition.bind(document)
    document.startViewTransition = (arg) => { log.push('V view-transition'); return start(arg) }
  }
  window.__motion = {
    take: () => log.splice(0),
    /** The distinct boxes of the first element that matches `sel`, frame by frame, for `ms` ms. */
    track: (sel, ms) => new Promise((done) => {
      const boxes = []
      const t0 = performance.now()
      const frame = () => {
        const el = document.querySelector(sel)
        if (el) {
          const r = el.getBoundingClientRect()
          const box = [r.x, r.y, r.width, r.height].map((v) => Math.round(v)).join(',')
          if (boxes.at(-1)?.box !== box) boxes.push({ box, at: Math.round(performance.now() - t0) })
        }
        if (performance.now() - t0 < ms) requestAnimationFrame(frame)
        else done(boxes)
      }
      frame()
    }),
  }
}

export default async function reduceMotion({ page, app, expect, step, evidence, saveJson, phone, open }) {
  await page.addInitScript(probe)
  const found = {} // everything the probe saw, per step: saved as motion.json
  const motion = (label) => page.evaluate(() => window.__motion.take()).then((log) => {
    const moving = [...new Set(log.filter((entry) => !FADE.test(`${entry} `)))]
    found[label] = { moving, all: [...new Set(log)] }
    return moving
  })
  /** Runs `act` while tracking `sel`; returns the boxes it took and the non-fade animations that started. */
  const measure = async (label, sel, act, ms = 700) => {
    await motion(`${label}.before`) // drop what ran before the action
    const boxes = page.evaluate(([s, t]) => window.__motion.track(s, t), [sel, ms])
    await act()
    const result = { boxes: await boxes, moving: await motion(label) }
    found[label].boxes = result.boxes
    return result
  }
  /** Chooses `choice` in Preferences on page `p`. The choice is kept per browser, so each context sets its own. */
  const setMotion = async (choice, p = page) => {
    await p.goto(app('/preferences/appearance?tab=effects'))
    const group = p.getByRole('radiogroup', { name: 'Reduce motion' })
    await group.getByRole('radio', { name: choice, exact: true }).click()
    await expect(group.getByRole('radio', { name: choice, exact: true })).toBeChecked()
    return group
  }
  const reduced = () => page.evaluate(() => document.documentElement.hasAttribute('data-reduced-motion'))
  /** Waits until `link` is the current page in `rail` and its glass (the link's ::before) is the only one that shows.
      A link that is not drawn at this width (the phone's More) does not count. */
  const settle = async (rail, link) => {
    const current = rail.getByRole('link', { name: link, exact: true })
    await expect(current).toHaveAttribute('aria-current', 'page')
    await expect.poll(() => current.evaluate((el) => [...el.closest('nav').querySelectorAll('.side-rail-list a')].filter((a) => a.getClientRects().length)
      .filter((a) => a === el || getComputedStyle(a, '::before').opacity !== '0')
      .map((a) => [a === el, getComputedStyle(a, '::before').opacity])), { timeout: 5000 }).toEqual([[true, '1']])
  }

  try {
    step('rm-setting: Preferences → Appearance → Effects → Reduce motion → On turns reduced motion on at once')
    const group = await setMotion('On')
    expect(await reduced()).toBe(true)
    const look = await page.evaluate(() => JSON.parse(localStorage.getItem('kow-look') ?? '{}'))
    expect(look.reduceMotion).toBe('on')
    await evidence(page, 'rm-setting.on')

    step('rm-setting: the choice is kept after a reload')
    await page.reload()
    await expect(group.getByRole('radio', { name: 'On', exact: true })).toBeChecked()
    expect(await reduced()).toBe(true)

    if (!phone) await desktop()
    else await phoneJourney()

    step('rm-system: Follow system takes the device setting, and follows a change while the app runs')
    await setMotion('Follow system')
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await expect.poll(reduced).toBe(true)
    await page.emulateMedia({ reducedMotion: 'no-preference' })
    await expect.poll(reduced).toBe(false)

    step('rm-override: On and Off win over the device setting')
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await setMotion('Off')
    expect(await reduced()).toBe(false)
    await page.emulateMedia({ reducedMotion: 'no-preference' })
    await setMotion('On')
    expect(await reduced()).toBe(true)
    await evidence(page, 'rm-override')
  } finally {
    saveJson('motion', found)
  }

  async function desktop() {
    const lit = '.side-rail a[aria-current="page"]' // the rail's glass is the ::before of this link
    const rail = page.getByRole('navigation', { name: 'Main' })

    step('rm-rail: in Preferences, the rail glass fades to the chosen link')
    await page.goto(app('/preferences/general'))
    await settle(rail, 'General')
    let r = await measure('rm-rail', lit, () => rail.getByRole('link', { name: 'Player', exact: true }).click())
    await expect(page).toHaveURL(/#\/preferences\/player/)
    expect(r.moving, 'only fades run').toEqual([])
    expect(r.boxes.length, `the glass takes at most 2 places (from, to): ${JSON.stringify(r.boxes)}`).toBeLessThanOrEqual(2)
    await settle(rail, 'Player')
    await evidence(page, 'rm-rail')

    step('rm-rail-admin: in the admin portal, the rail glass fades too')
    const admin = await open('admin')
    await admin.addInitScript(probe)
    await setMotion('On', admin)
    await admin.goto(app('/admin/users'))
    const adminRail = admin.getByRole('navigation', { name: 'Main' })
    // Jobs is low in the rail and partly hidden: scroll it into view first, as a user does, or the click scrolls the
    // rail and the link moves with the list.
    const jobs = adminRail.getByRole('link', { name: 'Jobs', exact: true })
    await jobs.scrollIntoViewIfNeeded()
    await settle(adminRail, 'Users')
    await admin.evaluate(() => window.__motion.take())
    const adminBoxes = admin.evaluate((s) => window.__motion.track(s, 700), lit)
    await jobs.click()
    const adminLog = await admin.evaluate(() => window.__motion.take())
    const adminMoving = [...new Set(adminLog.filter((e) => !FADE.test(`${e} `)))]
    found['rm-rail-admin'] = { moving: adminMoving, all: [...new Set(adminLog)], boxes: await adminBoxes }
    await expect(admin).toHaveURL(/#\/admin\/jobs/)
    expect(adminMoving, 'only fades run').toEqual([])
    expect(found['rm-rail-admin'].boxes.length).toBeLessThanOrEqual(2)
    await settle(adminRail, 'Jobs')
    await evidence(admin, 'rm-rail-admin')
    await admin.context().close()

    step('rm-menu: the account menu fades in, it does not scale or slide')
    r = await measure('rm-menu', '[role=menu]', () => page.getByRole('button', { name: 'Account menu' }).click())
    await expect(page.getByRole('menu')).toBeVisible()
    expect(r.moving, 'only fades run').toEqual([])
    expect(r.boxes.length, JSON.stringify(r.boxes)).toBeLessThanOrEqual(1)
    await evidence(page, 'rm-menu')
    await page.keyboard.press('Escape')

    step('rm-hero: the Home hero changes title with a fade, not a slide')
    await page.goto(app('/'))
    const next = page.getByRole('button', { name: /^Next: / })
    await expect(next).toBeVisible()
    // The arrows show while the pointer is on the hero; the first shelf's heading overlaps their lower edge, so point
    // at the hero, then at the arrow's upper half.
    await page.mouse.move(640, 250)
    const target = (await next.getAttribute('aria-label')).replace(/^Next: /, '')
    r = await measure('rm-hero', '.hero', () => next.click({ position: { x: 10, y: 5 } }))
    await expect(page.getByRole('button', { name: /^Previous: / })).not.toHaveAccessibleName(`Previous: ${target}`)
    await expect(page.getByRole('link', { name: target, exact: true }).first(), 'the hero shows the next title').toBeVisible()
    expect(r.moving, 'only fades run').toEqual([])

    step('rm-title: a poster on Home opens its title page straight away: no zoom, no slide, no skeleton')
    // The cards have a button each, but its name is the title and year: the class finds the first card of a shelf.
    const poster = page.locator('.hm-row .hm-open').first()
    await expect(poster).toBeVisible()
    await motion('rm-title.before')
    const frames = page.evaluate(() => new Promise((done) => {
      const seen = []
      const t0 = performance.now()
      const frame = () => {
        if (location.hash.startsWith('#/title/')) {
          seen.push({ at: Math.round(performance.now() - t0), skeleton: [...document.querySelectorAll('.sk')].some((el) => el.getClientRects().length) })
        }
        if (performance.now() - t0 < 2500 && seen.length < 20) requestAnimationFrame(frame)
        else done(seen)
      }
      frame()
    }))
    await poster.click()
    await expect(page).toHaveURL(/#\/title\//)
    const titleFrames = await frames
    const titleMoving = await motion('rm-title')
    found['rm-title'].frames = titleFrames
    expect(titleFrames.length, 'the title page rendered').toBeGreaterThan(0)
    expect(titleFrames.filter((f) => f.skeleton), 'no frame of the title page shows a loading skeleton').toEqual([])
    expect(titleMoving, 'only fades run').toEqual([])
    await evidence(page, 'rm-title')

    step('rm-control: with Reduce motion Off, the same account menu moves as it opens (the probe sees motion)')
    await setMotion('Off')
    expect(await reduced()).toBe(false)
    await page.goto(app('/preferences/general'))
    await settle(rail, 'General')
    r = await measure('rm-control', '[role=menu]', () => page.getByRole('button', { name: 'Account menu' }).click())
    expect(r.moving.length, 'the control sees a non-fade transition').toBeGreaterThan(0)
    expect(r.boxes.length, 'the control sees the menu move').toBeGreaterThanOrEqual(3)
    await page.keyboard.press('Escape')
  }

  async function phoneJourney() {
    const cdp = await page.context().newCDPSession(page)
    const touch = (type, points) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: points })
    /** A finger drag from (x1,y1) to (x2,y2); returns the boxes of `sel` in the 600 ms after the finger lifts. */
    const drag = async (label, sel, [x1, y1], [x2, y2]) => {
      await touch('touchStart', [{ x: x1, y: y1 }])
      for (let i = 1; i <= 6; i++) { await touch('touchMove', [{ x: x1 + ((x2 - x1) * i) / 6, y: y1 + ((y2 - y1) * i) / 6 }]); await page.waitForTimeout(16) }
      await motion(`${label}.during`) // following the finger is allowed: only what runs after release counts
      const boxes = page.evaluate((s) => window.__motion.track(s, 600), sel)
      await touch('touchEnd', [])
      const after = { boxes: await boxes, moving: await motion(label) }
      found[label].boxes = after.boxes
      return after
    }
    // The phone hero and sheet have no role for their moving part: `.ph-track` is the hero's strip of pages, `.drawer`
    // the title sheet.

    step('rm-phone-hero: a short swipe on the Home hero snaps back at once when the finger lifts')
    await page.goto(app('/'))
    await expect(page.locator('.ph-track')).toBeVisible()
    let r = await drag('rm-phone-hero', '.ph-track', [340, 300], [200, 300])
    expect(r.moving, 'only fades run').toEqual([])
    expect(r.boxes.length, `the strip takes at most 2 places after release: ${JSON.stringify(r.boxes)}`).toBeLessThanOrEqual(2)

    step('rm-phone-sheet: a poster opens the title sheet; a half drag of the sheet snaps back at once')
    await page.locator('.hm-row .hm-open').first().tap()
    await expect(page).toHaveURL(/#\/title\//)
    await expect(page.locator('.drawer')).toBeVisible()
    await page.waitForTimeout(800)
    await evidence(page, 'rm-phone-sheet')
    r = await drag('rm-phone-sheet', '.drawer', [195, 30], [195, 120])
    expect(r.moving, 'only fades run').toEqual([])
    expect(r.boxes.length, JSON.stringify(r.boxes)).toBeLessThanOrEqual(2)

    step('rm-control: with Reduce motion Off, the same hero swipe glides back (the probe sees motion)')
    await setMotion('Off')
    await page.goto(app('/'))
    await expect(page.locator('.ph-track')).toBeVisible()
    r = await drag('rm-control', '.ph-track', [340, 300], [200, 300])
    expect(r.boxes.length, 'the control sees the strip glide').toBeGreaterThanOrEqual(4)
    await setMotion('On')
  }
}
