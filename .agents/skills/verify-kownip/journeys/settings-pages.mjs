// Feature map: features/settings-pages.md. Every settings page, and every tab on it, lays out cleanly at ultrawide
// (2560), desktop (1440) and phone (390) width: no error, no sideways scroll, no control over its text or outside
// the page, and on a wide screen the page keeps its width (--set-page-w) in the middle.
// Run: node <skill>/bin/verify-kownip.mjs launch, then drive settings-pages
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'

/** The admin's settings pages. Each is a .kow-set-page; its tabs are found and clicked by the journey. */
const ADMIN_PAGES = [
  ['settings', '/admin/settings'], ['playback', '/admin/playback/settings/playback'], ['library-settings', '/admin/library/settings/defaults'],
  ['jobs-settings', '/admin/jobs/settings'], ['developer', '/admin/developer'], ['security', '/admin/security/signin'],
]
/** The widths. The page width (--set-page-w, 1200px) shows only where the content column is wider than it. */
const VIEWPORTS = [['ultrawide', { width: 2560, height: 1080 }], ['desktop', { width: 1440, height: 900 }], ['phone', null]]
const SET_PAGE_W = 1200
/** An error panel or a missing page. */
const BROKEN = /^(Not found|Couldn't load.*|Could not load.*|Something went wrong.*)$/m

export default async function settingsPages({ open, app, expect, step, evidence, saveJson, evidenceDir }) {
  const gallery = [] // { who, page, tab, device, label }
  const found = [] // every problem, for problems.json; the journey fails at the end if there is one

  const session = async (who, device, size) => {
    const page = await open(who, { phone: device === 'phone' })
    if (size) await page.setViewportSize(size)
    // A copy of the data can hold a live Watch Party; its invite covers a phone's tabs. Close it, as a person would.
    const invite = page.locator('.wp-mob-notice')
    await page.addLocatorHandler(invite, () => invite.getByRole('button').filter({ hasNotText: 'Join' }).first().click())
    page.problems = []
    page.on('pageerror', (e) => page.problems.push(`script error: ${String(e).split('\n')[0]}`))
    page.on('response', (r) => { if (r.status() >= 500 && r.url().includes('/api/')) page.problems.push(`${r.status()} ${new URL(r.url()).pathname}`) })
    return page
  }
  const settle = async (page) => {
    await page.waitForLoadState('networkidle', { timeout: 8000 }).catch(() => {})
    await page.waitForTimeout(500) // the area's fade between tabs (Settings.css, .kow-set-fade); a shot during it is half faded
  }

  /** What is wrong with the layout of the page as it is now. Run in the page. */
  const layout = (page, wide) => page.evaluate(({ wide, max }) => {
    const out = []
    const visible = (e) => e.checkVisibility?.() ?? true
    const r = (e) => e.getBoundingClientRect()
    const overflow = document.documentElement.scrollWidth - window.innerWidth
    if (overflow > 1) out.push(`scrolls sideways by ${overflow}px`)
    const root = document.querySelector('.kow-set-page')
    if (!root) return [...out, 'no .kow-set-page on the page']
    const box = r(root)
    // A page can be narrower on purpose (Preferences' [data-narrow] sections are 720px); it keeps its own cap.
    max = Math.min(max, parseFloat(getComputedStyle(root).maxWidth) || max)
    // Above the phone layout the page is zoomed by --hero-scale (Shell.css, since #77): its cap is in page pixels.
    max = Math.round(max * (root.currentCSSZoom ?? 1))
    if (box.width > max + 1) out.push(`page is ${Math.round(box.width)}px wide, over ${max}px`)
    const parent = root.parentElement
    const ps = getComputedStyle(parent)
    const inner = { left: r(parent).left + parseFloat(ps.paddingLeft), right: r(parent).right - parseFloat(ps.paddingRight) }
    const room = inner.right - inner.left
    if (wide || room > max + 2) {
      const skew = Math.abs((box.left - inner.left) - (inner.right - box.right))
      if (skew > 2) out.push(`page is not centred: ${Math.round(box.left - inner.left)}px left, ${Math.round(inner.right - box.right)}px right`)
    }
    if (room <= max && Math.abs(box.width - room) > 2) out.push(`page is ${Math.round(box.width)}px in a ${Math.round(room)}px column: it should fill it`)
    for (const row of document.querySelectorAll('.kow-set-row')) {
      if (!visible(row)) continue
      const name = row.querySelector('.kow-set-name')?.textContent?.trim() ?? '(a row)'
      const rb = r(row)
      if (rb.right > box.right + 1) out.push(`${name}: row goes ${Math.round(rb.right - box.right)}px past the page`)
      const text = row.querySelector(':scope > .kow-set-text')
      const control = row.querySelector(':scope > .kow-set-control')
      if (text && control && visible(control)) {
        const t = r(text), c = r(control)
        const x = Math.min(t.right, c.right) - Math.max(t.left, c.left)
        const y = Math.min(t.bottom, c.bottom) - Math.max(t.top, c.top)
        if (x > 1 && y > 1) out.push(`${name}: control lies over its text`)
        if (c.right > rb.right + 1 || c.left < rb.left - 1) out.push(`${name}: control is outside its row`)
        for (const kid of control.querySelectorAll('*')) {
          if (!visible(kid)) continue
          const k = r(kid)
          if (k.width && (k.right > rb.right + 1 || k.left < rb.left - 1)) { out.push(`${name}: a part of the control is outside its row`); break }
        }
        // Text taller or wider than its own box spills over its neighbours (an option label that wraps in a fixed height).
        for (const kid of control.querySelectorAll('span, label, button')) {
          // A label kept only for screen readers (1px, clipped: Preferences' switch labels) is not seen, so it cannot spill.
          const seen = r(kid).width > 2 && r(kid).height > 2 && getComputedStyle(kid).clipPath === 'none'
          if (!seen || !visible(kid) || !kid.textContent.trim() || kid.querySelector('input:not([type=radio]):not([type=checkbox]), textarea')) continue
          if (kid.scrollHeight > kid.clientHeight + 1 || kid.scrollWidth > kid.clientWidth + 1) { out.push(`${name}: text "${kid.textContent.trim().slice(0, 30)}" spills out of its box`); break }
        }
      }
    }
    return [...new Set(out)]
  }, { wide, max: SET_PAGE_W })

  /** One state of one page: checks, a full-height screenshot, and the problems found. */
  const check = async (page, who, device, name, tab) => {
    await settle(page)
    const label = `${who}-${device}.${name}${tab ? `.${tab.replace(/\W+/g, '-').toLowerCase()}` : ''}`
    await evidence(page, label, { fullPage: true })
    gallery.push({ who, page: name, tab: tab ?? '', device, label })
    const text = await page.evaluate(() => document.body.innerText)
    const problems = [...page.problems, ...(await layout(page, device === 'ultrawide'))]
    if (BROKEN.test(text)) problems.push(`error or missing page: ${text.match(BROKEN)[0]}`)
    page.problems.length = 0
    for (const p of problems) found.push({ label, url: page.url(), problem: p })
    return problems
  }

  /** The visible tabs, by accessible name. Two-level pages show the second row only for the open first-level tab. */
  const tabNames = (page) => page.getByRole('tab').evaluateAll((tabs) => tabs.filter((t) => t.checkVisibility?.() ?? true).map((t) => t.textContent.trim()))

  /** Open the page, then click each tab it has, also the tabs that a click shows. */
  const sweep = async (page, who, device, name, route) => {
    await page.goto('about:blank')
    await page.goto(app(route))
    await expect(page.locator('.kow-set-page')).toBeVisible()
    const seen = new Set()
    const first = await tabNames(page)
    if (!first.length) return check(page, who, device, name, null)
    for (;;) {
      const next = (await tabNames(page)).find((t) => !seen.has(t))
      if (!next) break
      seen.add(next)
      await page.getByRole('tab', { name: next, exact: true }).first().click()
      await expect(page.getByRole('tab', { name: next, exact: true }).first()).toHaveAttribute('aria-selected', 'true')
      await check(page, who, device, name, next)
    }
  }

  for (const [device, size] of VIEWPORTS) {
    step(`set-pages-admin: admin at ${device}, Advanced on so every setting is listed`)
    const admin = await session('admin', device, size)
    await admin.goto(app('/admin/settings'))
    const advanced = admin.getByRole('switch', { name: 'Advanced' })
    await expect(advanced).toBeVisible()
    if (!(await advanced.isChecked())) await advanced.click()
    await expect(advanced).toBeChecked()
    for (const [name, route] of ADMIN_PAGES) await sweep(admin, 'admin', device, name, route)
    await admin.context().close()

    step(`set-pages-prefs: viewer at ${device}, each Preferences section from its navigation`)
    const viewer = await session('viewer', device, size)
    await viewer.goto(app('/preferences/appearance'))
    await expect(viewer.locator('.kow-set-page')).toBeVisible()
    const sections = await viewer.locator('a[href*="#/preferences/"]').evaluateAll((as) => [...new Set(as.map((a) => a.getAttribute('href').split('#')[1]))])
    expect(sections.length, 'Preferences has sections').toBeGreaterThan(1)
    for (const route of sections) await sweep(viewer, 'viewer', device, `prefs-${route.split('/').pop()}`, route)
    await viewer.context().close()
  }

  saveJson('problems', found)
  writeGallery(evidenceDir, gallery)
  step(`evidence gallery.html (${gallery.length} screenshots), problems.json (${found.length})`)
  expect(found, 'layout and error problems on settings pages').toEqual([])
}

/** A contact sheet: each page and tab with its ultrawide, desktop and phone shots side by side. */
function writeGallery(dir, shots) {
  const rows = new Map()
  for (const s of shots) {
    const key = `${s.who} ${s.page} ${s.tab}`
    const row = rows.get(key) ?? { ...s, shots: {} }
    row.shots[s.device] = `${s.label}.png`
    rows.set(key, row)
  }
  const cell = (src) => (src ? `<a href="${src}"><img src="${src}" loading="lazy"></a>` : '<div class="none">not at this width</div>')
  const html = `<!doctype html><meta charset="utf-8"><title>kownip settings pages</title>
<style>body{font:14px system-ui;background:#111;color:#ddd;margin:24px}h2{font-size:15px;margin:28px 0 8px}
.row{display:grid;grid-template-columns:2560fr 1440fr 390fr;gap:16px;align-items:start}img{width:100%;border:1px solid #333;border-radius:6px}
.none{color:#777;padding:12px}</style>
<h1>kownip settings pages: ultrawide (2560), desktop (1440), phone (390)</h1>
${[...rows.values()].map((r) => `<h2>${r.who}: ${r.page}${r.tab ? ` / ${r.tab}` : ''}</h2><div class="row">${cell(r.shots.ultrawide)}${cell(r.shots.desktop)}${cell(r.shots.phone)}</div>`).join('\n')}`
  writeFileSync(join(dir, 'gallery.html'), html)
}
