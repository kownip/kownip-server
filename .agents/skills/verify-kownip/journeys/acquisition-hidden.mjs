// Feature map: features/acquisition-hidden.md. With acquisition off, no page shows anything that only acquisition
// uses, and every page still lays out cleanly, at desktop and phone width, for an admin and a viewer.
// Run: node <skill>/bin/verify-kownip.mjs launch --fresh, then drive acquisition-hidden
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'

const SETTING = 'KOWNIP_ACQUISITION_ENABLED'

/** Text that only acquisition puts on screen. Matched per line of visible text and per visible aria-label, title
    and placeholder, case-sensitive. Each was seen in the app with acquisition on; the control step proves it. */
const DENY = [
  /Not in [Yy]our [Ll]ibrar(y|ies)/, /Not Downloaded/, /\b(All|\d+) [Dd]ownloaded\b/, /^Airs\b/, /My Requests/,
  /^Requests?$/, /^Request\b(?! ID)/, /^Releases$/, /Download [Cc]lients?/, /Indexers?\b/, /Usenet(?! Post List Cleanup)/,
  /Torrent/, /\bMonitor(ed|ing)\b/, /Quality [Pp]rofiles?/, /Search (Movie|Monitored|Online)/, /\bWanted\b/, /\bGrab(bed|s)?\b/,
  /Blocklist/, /Custom [Ff]ormats?/, /Cutoff/, /on[- ]demand/i, /Not Monitored/, /^Manual Search$/,
]
/** The routes of acquisition and online search (the list in src/server/app_tests_acquisition.rs). The app must not
    even ask for them while it is off. The path alone says it: PATCH of a season or an episode and the qualities
    routes are left out, because their paths are not acquisition's only. */
const ASK = /^\/api\/v1\/(requests|search\/online|admin\/(indexers|indexer-tests|download-clients|downloaders|download-queue|grabs|blocklist|quality-profiles|custom-formats|custom-format-tests|library-profiles|release-searches|requests\/|tags|libraries\/[^/]+\/quality-profile|series\/[^/]+\/(monitoring|search)|movies\/[^/]+\/(search|release-search)|episodes\/([^/]+\/search|monitored)|history\/[^/]+\/failed|files\/[^/]+\/health-check))(\/|$)|^\/api\/v1\/titles\/[^/]+\/acquisition/
/** An error panel or a missing page. */
const BROKEN = /^(Not found|Couldn't load.*|Could not load.*|Something went wrong.*)$/m

/** The pages a viewer can open. `phone` ones exist only at phone width. */
const VIEWER_PAGES = (ids) => [
  ['home', '/'], ['libraries', '/library'], ['library-films', `/library/${ids.films}`], ['library-shows', `/library/${ids.shows}`],
  ['movie', `/title/${ids.movie}`], ['series', `/title/${ids.series}`], ['search-online-title', '/search?q=dune'],
  ['search-library-title', '/search?q=test'], ['search-filtered', '/search?q=test&kind=movie'], ['watch-party', '/watch-party'],
  ...['appearance', 'playback', 'home', 'libraries', 'notifications', 'account', 'security', 'devices'].map((p) => [`prefs-${p}`, `/preferences/${p}`]),
  ['more', '/more', 'phone'], ['more-prefs', '/more/preferences', 'phone'],
]
/** The admin portal, every page of the side rail and its settings tabs. */
const ADMIN_PAGES = (ids) => [
  ...['dashboard', 'library', 'library/settings/defaults', 'library/settings/metadata', 'library/settings/segments', 'library/settings/naming', 'jobs',
    'jobs/settings', 'queue', 'settings', 'settings?area=signin', 'settings?area=logs', 'playback', 'playback/settings/playback', 'playback/settings/transcoding',
    'users', 'apps', 'library/settings/sharing', 'apps/keys', 'issues', 'logs',
    'developer'].map((p) => [`admin-${p.replace(/\W+/g, '-')}`, `/admin/${p}`]),
  ...(ids.job ? [['admin-job', `/admin/jobs/${ids.job}`]] : []),
  ['more-system', '/more/system', 'phone'],
]

/** The acquisition pages of the portal (ACQUISITION_ROUTES in kow/apps/app/src/admin/AdminRoutes.tsx). Each is Not
    found while acquisition is off. */
const GONE = ['/admin/requests', '/admin/requests/settings', '/admin/releases', '/admin/releases/profiles',
  '/admin/releases/formats', '/admin/releases/sizes', '/admin/download', '/admin/download/history',
  '/admin/download/blocklist', '/admin/download/indexers', '/admin/download/clients', '/admin/download/downloader', '/admin/acquisition']

export default async function acquisitionHidden(t) {
  const { open, app, expect, step, evidence, saveJson, api, restartMoss, evidenceDir, state } = t
  if (!state.fresh) throw new Error('this journey needs a fresh install: `stop`, then `launch --fresh`')
  const serverSays = async () => (await (await fetch(`${state.mossUrl}/api/v1/server`)).json()).acquisition
  if (await serverSays() !== false) throw new Error('acquisition is on. A failed drive left it so: `stop`, then `launch --fresh`')

  const admin = await api()
  const libraries = (await admin.get('/api/v1/libraries')).items
  const lib = (kind) => libraries.find((l) => l.kind === kind).id
  const titles = async (kind) => (await admin.get(`/api/v1/libraries/${lib(kind)}/titles`)).items
  const ids = {
    films: lib('movies'), shows: lib('shows'),
    movie: (await titles('movies')).find((i) => i.title === 'Test Movie').id,
    series: (await titles('shows')).find((i) => i.title === 'Breaking Bad').id,
    job: (await admin.get('/api/v1/jobs')).items[0]?.id,
  }
  saveJson('ids', ids)

  const gallery = [] // [label, who, device, route] of each screenshot, for gallery.html

  /** A signed-in page that records script errors, server errors and acquisition requests. */
  const session = async (who, phone) => {
    const page = await open(who, { phone })
    page.problems = []
    page.on('pageerror', (e) => page.problems.push(`script error: ${String(e).split('\n')[0]}`))
    page.on('request', (r) => { const path = new URL(r.url()).pathname; if (ASK.test(path)) page.problems.push(`asked ${r.method()} ${path}`) })
    page.on('response', (r) => { if (r.status() >= 500 && r.url().includes('/api/')) page.problems.push(`${r.status()} ${new URL(r.url()).pathname}`) })
    return page
  }
  /** A new load: the page has the running server's answer and nothing from the state before it. */
  const visit = async (page, route) => {
    await page.goto('about:blank')
    await page.goto(app(route))
    await page.waitForLoadState('networkidle', { timeout: 8000 }).catch(() => {})
    await expect(page.locator('#root, body').first()).not.toBeEmpty()
    await page.waitForTimeout(400) // animations of the page's entry; a screenshot during one shows a half-faded page
  }
  /** Every line a user can read on the page, plus the names of icon buttons and the hints of fields. */
  const visibleText = (page) => page.evaluate(() => {
    const names = [...document.querySelectorAll('[aria-label],[title],[placeholder]')]
      .filter((e) => e.checkVisibility?.() ?? true)
      .map((e) => e.getAttribute('aria-label') ?? e.getAttribute('title') ?? e.getAttribute('placeholder'))
    // "Download" alone is also the menu item that saves a file to the device; only a link of that name is the
    // acquisition page.
    const links = [...document.querySelectorAll('a')].filter((a) => a.checkVisibility?.() ?? true)
      .map((a) => a.innerText.trim()).filter((t) => /^(Requests|Releases|Download)$/.test(t)).map((t) => `link ${t}`)
    return [...links, ...document.body.innerText.split('\n'), ...names].map((l) => l.trim()).filter(Boolean)
  })
  const acquisitionText = (lines) => [...new Set(lines.filter((l) => DENY.some((d) => d.test(l))))]
  /** Width beyond the viewport: a page that scrolls sideways. */
  const overflow = (page) => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
  /** A menu that lost all items of a group keeps no divider at an edge or next to another divider. */
  const strayDividers = (menu) => menu.evaluate((m) => {
    const kids = [...m.querySelectorAll(':scope [role=menuitem], :scope [role=separator]')]
    return kids.filter((k, i) => k.getAttribute('role') === 'separator' && (i === 0 || i === kids.length - 1 || kids[i - 1].getAttribute('role') === 'separator')).length
  })

  /** One page in the off state: nothing of acquisition, nothing broken, no sideways scroll, and a screenshot. */
  const sweep = async (page, who, device, name, route) => {
    page.problems.length = 0
    await visit(page, route)
    const lines = await visibleText(page)
    const label = `${who}-${device}.${name}`
    await evidence(page, label, { fullPage: true })
    gallery.push([label, who, device, route])
    expect(acquisitionText(lines), `${label}: acquisition text on ${route}`).toEqual([])
    expect(lines.join('\n'), `${label}: an error or a missing page on ${route}`).not.toMatch(BROKEN)
    expect(await overflow(page), `${label}: ${route} scrolls sideways`).toBeLessThanOrEqual(1)
    expect(page.problems, `${label}: ${route}`).toEqual([])
  }

  /** The More menu of a title: no acquisition item, and no divider left over from a group that was removed. */
  const titleMenu = async (page, who, device, name, route, { check = true } = {}) => {
    page.problems.length = 0
    await visit(page, route)
    const button = page.getByRole('button', { name: /^More/ })
    // A viewer's series has one too: it is checked like the rest. The one beside the large button and the one in the bar have the same entries.
    await button.first().click()
    const menu = page.getByRole('menu').last()
    await expect(menu.getByRole('menuitem').first()).toBeVisible()
    await page.waitForTimeout(300) // the menu's entry animation
    const items = await menu.getByRole('menuitem').allInnerTexts()
    const label = `${who}-${device}.${name}-menu`
    const dividers = await strayDividers(menu)
    await evidence(page, label)
    await page.keyboard.press('Escape')
    if (!check) return items
    gallery.push([label, who, device, `${route} (More)`])
    expect(acquisitionText(items.flatMap((i) => i.split('\n'))), `${label}: acquisition items`).toEqual([])
    expect(items.length, `${label}: the menu has items`).toBeGreaterThan(0)
    expect(dividers, `${label}: stray dividers`).toBe(0)
    expect(page.problems, label).toEqual([])
    return items
  }

  /** The quick search pane on Home: its chips have no "My Requests". Desktop only; the phone has no pane. */
  const searchPane = async (page) => {
    await visit(page, '/')
    await page.locator('body').click({ position: { x: 5, y: 5 } })
    await page.keyboard.press('/')
    const pane = page.getByRole('dialog', { name: 'Search', exact: true })
    await expect(pane).toBeVisible()
    await expect(pane.getByText('Titles', { exact: true }).first()).toBeVisible()
    return pane
  }

  for (const [who, device] of [['admin', 'desktop'], ['admin', 'phone'], ['viewer', 'desktop'], ['viewer', 'phone']]) {
    const phone = device === 'phone'
    const page = await session(who, phone)
    // The one-time "/" tip covers the search pane on a new profile; mark it seen (search-pane.md).
    await page.addInitScript(() => { try { localStorage.setItem('kow.tip.slash', '1') } catch { /* about:blank */ } })
    if (who === 'admin') {
      step(`hidden-settings: ${who}-${device}, Settings in Advanced mode, so that every setting is listed`)
      await visit(page, '/admin/settings')
      const advanced = page.getByRole('switch', { name: 'Advanced' })
      if (!(await advanced.isChecked())) await advanced.click()
      await expect(advanced).toBeChecked()
    }
    const pages = [...VIEWER_PAGES(ids), ...(who === 'admin' ? ADMIN_PAGES(ids) : [])].filter(([, , only]) => !only || (only === 'phone') === phone)
    step(`hidden-pages: ${who}-${device}, ${pages.length} pages`)
    for (const [name, route] of pages) await sweep(page, who, device, name, route)
    if (who === 'admin') {
      step(`hidden-gone: ${who}-${device}, the addresses of acquisition pages are Not found, in a clean page`)
      for (const route of GONE) {
        await visit(page, route)
        await expect(page.getByRole('heading', { name: 'Not Found', level: 1 }), route).toBeVisible()
        expect(acquisitionText(await visibleText(page)), `${route}: acquisition text`).toEqual([])
        expect(await overflow(page), `${route} scrolls sideways`).toBeLessThanOrEqual(1)
      }
      await evidence(page, `${who}-${device}.gone`)
    }
    step(`hidden-discover: ${who}-${device}, the address of a title that no library holds (#/discover/<id>) goes to Home`)
    await visit(page, '/discover/tmdb-movie-1')
    await expect(page).toHaveURL(/#\/$/)
    expect(acquisitionText(await visibleText(page)), `${who}-${device}: /discover/<id> acquisition text`).toEqual([])
    step(`hidden-menus: ${who}-${device}, the More menu of a movie and a series`)
    await titleMenu(page, who, device, 'movie', `/title/${ids.movie}`)
    await titleMenu(page, who, device, 'series', `/title/${ids.series}`)
    if (!phone) {
      step(`hidden-pane: ${who}-${device}, the search pane on Home has no "My Requests" chip`)
      const pane = await searchPane(page)
      await expect(pane.getByText('My Requests')).toHaveCount(0)
      await evidence(page, `${who}-${device}.search-pane`)
      gallery.push([`${who}-${device}.search-pane`, who, device, '/ (press /)'])
    }
    await page.context().close()
  }

  // The control: the same scanner, with acquisition on, finds acquisition text on the pages that have it. Without
  // this, a scanner that matched nothing would pass every page above.
  step('hidden-control: acquisition on; the scanner finds its text where the app shows it')
  await admin.patch('/api/v1/admin/config', { [SETTING]: 'true' })
  await restartMoss()
  expect(await serverSays()).toBe(true)
  const found = {}
  const on = await session('admin', false)
  for (const [name, route] of [['search', '/search?q=dune'], ['series', `/title/${ids.series}`], ['admin-nav', '/admin/dashboard'], ['settings', '/admin/settings']]) {
    await visit(on, route)
    found[name] = acquisitionText(await visibleText(on))
    await evidence(on, `control.${name}`)
  }
  found.menu = acquisitionText((await titleMenu(on, 'control', 'desktop', 'movie', `/title/${ids.movie}`, { check: false })).flatMap((i) => i.split('\n')))
  const pane = await searchPane(on)
  found.pane = acquisitionText((await pane.innerText()).split('\n'))
  saveJson('control.found', found)
  for (const name of ['search', 'series', 'admin-nav', 'menu', 'pane']) expect(found[name], `control: acquisition text on ${name}`).not.toEqual([])
  await on.context().close()

  step('clean up: no choice, so the install is off as it began')
  await (await api()).patch('/api/v1/admin/config', { [SETTING]: null })
  await restartMoss()
  expect(await serverSays()).toBe(false)

  writeGallery(evidenceDir, gallery)
  step(`evidence gallery.html (${gallery.length} screenshots)`)
}

/** A contact sheet: each page with its desktop and phone screenshots side by side, admin first, then viewer. */
function writeGallery(dir, shots) {
  const rows = new Map()
  for (const [label, who, device, route] of shots) {
    const key = `${who} ${label.split('.').slice(1).join('.')}`
    const row = rows.get(key) ?? { who, page: label.split('.').slice(1).join('.'), route, shots: {} }
    row.shots[device] = `${label}.png`
    rows.set(key, row)
  }
  const cell = (src) => (src ? `<a href="${src}"><img src="${src}" loading="lazy"></a>` : '<div class="none">no such page</div>')
  const html = `<!doctype html><meta charset="utf-8"><title>kownip, acquisition off</title>
<style>body{font:14px system-ui;background:#111;color:#ddd;margin:24px}h2{font-size:15px;margin:28px 0 8px}code{color:#9c6}
.row{display:grid;grid-template-columns:1280fr 390fr;gap:16px;align-items:start}img{width:100%;border:1px solid #333;border-radius:6px}
.none{color:#777;padding:12px}</style>
<h1>kownip with acquisition off: desktop (1280) and phone (390)</h1>
${[...rows.values()].map((r) => `<h2>${r.who}: ${r.page} <code>${r.route}</code></h2><div class="row">${cell(r.shots.desktop)}${cell(r.shots.phone)}</div>`).join('\n')}`
  writeFileSync(join(dir, 'gallery.html'), html)
}
