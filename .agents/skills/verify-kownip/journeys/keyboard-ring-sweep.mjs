// Feature map: features/keyboard-ring.md (sweep). On every route, a pointer opens each control that opens something,
// Esc closes it, and no focus ring and no keyboard mode may appear. Use `launch --fresh`.
// Run: node <skill>/bin/verify-kownip.mjs drive keyboard-ring-sweep
const ONLY = process.env.SWEEP_ONLY?.split(',') // limit the seed routes, for a quick run: SWEEP_ONLY=/watch-party
const VIEWER = ['/', '/search', '/library', '/watch-party', '/preferences', '/preferences/appearance', '/preferences/playback', '/more']
const ADMIN = ['/admin/dashboard', '/admin/libraries', '/admin/users', '/admin/jobs', '/admin/jobs/settings', '/admin/issues', '/admin/requests',
  '/admin/queue', '/admin/history', '/admin/insights', '/admin/logs', '/admin/apps', '/admin/settings', '/admin/library/settings',
  '/admin/download/clients', '/admin/download/indexers', '/admin/releases/profiles', '/admin/releases/formats', '/admin/releases/sizes', '/admin/acquisition']
/** Buttons whose click ends the session, deletes data or leaves the app. */
const SKIP = /sign out|log ?out|delete|remove|shut ?down|restart|reset|wipe|purge|clear|revoke|resume|stop|cancel job|leave|close room|end room/i
const CONTROLS = 'button, [role="button"], [aria-haspopup], [role="tab"], summary, tr[tabindex], [role="row"][tabindex], a[href^="#/"]'
const PER_ROUTE = 30
const MAX_ROUTES = 70

function probe() {
  const el = document.activeElement
  const mode = document.documentElement.dataset.inputMode ?? 'pointer'
  if (!el || el === document.body) return { mode, focused: false }
  const look = () => [null, '::after', '::before'].map((p) => { const c = getComputedStyle(el, p); return `${c.outlineStyle} ${c.outlineWidth} ${c.outlineColor} | ${c.boxShadow}` }).join(' || ')
  const withFocus = look()
  const textField = el.matches('input:not([type=checkbox],[type=radio],[type=range],[type=button],[type=submit]), textarea, [contenteditable]')
  const what = `${el.tagName.toLowerCase()}${el.className ? '.' + String(el.className).trim().split(/\s+/).slice(0, 2).join('.') : ''} "${(el.getAttribute('aria-label') || el.textContent || '').trim().slice(0, 30)}"`
  el.blur()
  const ring = look() !== withFocus
  el.focus({ preventScroll: true })
  return { mode, focused: true, what, ring, textField }
}
const popupOpen = () => !!document.querySelector('dialog[open], [role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"], [aria-expanded="true"][aria-haspopup]')
/** The visible, enabled controls that look like they open something. A stable list of handles (index into the DOM). */
function triggers([skip, sel]) {
  const re = new RegExp(skip.source, skip.flags)
  const seen = new Set()
  return [...document.querySelectorAll(sel)].map((el, i) => ({ el, i })).filter(({ el }) => {
    const r = el.getBoundingClientRect()
    const name = (el.getAttribute('aria-label') || el.textContent || '').trim().replace(/\s+/g, ' ').slice(0, 60)
    if (!name || r.width < 4 || r.height < 4 || el.disabled || el.getAttribute('aria-disabled') === 'true' || el.closest('[inert],[hidden]') || re.test(name)) return false
    if (getComputedStyle(el).visibility === 'hidden' || r.bottom < 0 || r.top > innerHeight || r.right < 0 || r.left > innerWidth) return false
    if (seen.has(name)) return false
    seen.add(name)
    return true
  }).slice(0, 60).map(({ i, el }) => ({ i, name: (el.getAttribute('aria-label') || el.textContent || '').trim().replace(/\s+/g, ' ').slice(0, 60) }))
}

export default async function sweep({ page, open, app, step, saveJson, expect }) {
  const admin = await open('admin')
  const queue = []
  const known = new Set([...VIEWER, ...ADMIN])
  /** A click that moved to another page: sweep that page too (a title, a user, a job, a Watch Party room, the player). */
  const discover = (url) => {
    const route = '/' + (url.split('#/')[1] ?? '').split('?')[0]
    if (route === '/' || known.has(route) || known.size > MAX_ROUTES + 30) return
    known.add(route)
    queue.push(route)
    const title = route.match(/^\/title\/(.+)$/)
    if (title && !known.has(`/watch/${title[1]}`)) { known.add(`/watch/${title[1]}`); queue.push(`/watch/${title[1]}`) }
  }
  const bad = []
  const report = []
  async function sweepRoute(p, route) {
    await p.goto(app(route))
    await p.waitForLoadState('networkidle').catch(() => {})
    await p.waitForTimeout(800)
    const base = p.url()
    const list = await p.evaluate(triggers, [SKIP, CONTROLS]).catch(() => [])
    let opened = 0
    for (const t of list.slice(0, PER_ROUTE)) {
      if (p.url() !== base) { await p.goto(base); await p.waitForTimeout(500) }
      await p.mouse.move(3, 3)
      const handle = await p.evaluateHandle(([i, sel]) => document.querySelectorAll(sel)[i], [t.i, CONTROLS])
      const el = handle.asElement()
      if (!el) continue
      const wasOpen = await p.evaluate(popupOpen)
      try { await el.click({ timeout: 1500 }) } catch { continue }
      await p.waitForTimeout(450)
      if (p.url() !== base) { discover(p.url()); await p.goto(base); await p.waitForTimeout(500); continue }
      if (!(await p.evaluate(popupOpen)) || wasOpen) { await p.keyboard.press('Escape'); continue } // nothing opened
      opened++
      await p.keyboard.press('Escape')
      await p.waitForTimeout(600)
      const r = await p.evaluate(probe)
      const row = { route, trigger: t.name, ...r }
      report.push(row)
      if (r.mode !== 'pointer' || (r.ring && !r.textField)) { bad.push(row); step(`BAD ${route} "${t.name}": mode ${r.mode}, ring ${r.ring} on ${r.what}`) }
      if (await p.evaluate(popupOpen)) { await p.goto(base); await p.waitForTimeout(500) } // Esc did not close it: not a ring bug, start clean
    }
    step(`${route}: ${list.length} controls, ${opened} popups opened and closed with Esc`)
  }
  // A Watch Party room needs two clicks (Create room opens a form, the second Create room makes it), so discovery cannot find it.
  // A viewer is in one room at most: a second create answers 409, and the room the viewer is in is the one to sweep.
  await page.goto(app('/watch-party'))
  await page.getByRole('button', { name: 'Create Room' }).click()
  await page.getByRole('button', { name: 'Create Room' }).click()
  const room = await expect.poll(() => page.evaluate(() => fetch('/api/v1/watch-party/rooms/current').then((r) => (r.ok ? r.json() : null)))).not.toBeNull().then(() => page.evaluate(() => fetch('/api/v1/watch-party/rooms/current').then((r) => r.json())))
  discover(`#/watch-party/${room.code}`)
  for (const r of VIEWER) if (!ONLY || ONLY.includes(r)) await sweepRoute(page, r)
  for (const r of ADMIN) if (!ONLY || ONLY.includes(r)) await sweepRoute(admin, r)
  while (queue.length) { const r = queue.shift(); await sweepRoute(r.startsWith('/admin') ? admin : page, r) }
  await saveJson('keyboard-ring-sweep', { checked: report.length, bad, report })
  step(`popups checked: ${report.length}, violations: ${bad.length}`)
  expect(bad, `popups where Esc left a ring or keyboard mode: ${JSON.stringify(bad, null, 1)}`).toEqual([])
}
