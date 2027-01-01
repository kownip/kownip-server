// Feature map: features/acquisition.md. The acquisition switch: off on a fresh install, on, and off again.
// Run: node <skill>/bin/verify-kownip.mjs launch --fresh, then drive acquisition
const SETTING = 'KOWNIP_ACQUISITION_ENABLED'
const PAGES = ['requests', 'requests/settings', 'releases', 'releases/profiles', 'download', 'download/indexers', 'download/clients']
const NAV = ['Requests', 'Releases', 'Download']
/** One read route of each acquisition area. None may exist while the feature is off. */
const ROUTES = ['requests', 'admin/indexers', 'admin/download-clients', 'admin/download-queue', 'admin/grabs', 'admin/blocklist',
  'admin/quality-profiles', 'admin/custom-formats', 'admin/library-profiles', 'admin/tags', 'admin/downloaders'].map((r) => `/api/v1/${r}`)
/** A library server's own routes, which answer in both states. */
const LIBRARY_ROUTES = ['libraries', 'admin/config', 'admin/naming', 'admin/schedules', 'admin/dashboard', 'continue-watching'].map((r) => `/api/v1/${r}`)
const ONLINE_SEARCH = '/api/v1/search/online'
// The schedules only acquisition has (src/app/acquisition_tests.rs, off_starts_no_acquisition_timers_or_jobs).
// `usenet.layouts` stays while it is off: on-demand files read through the Usenet runtime (src/app/mod.rs).
const SCHEDULES = /^(downloads\.refresh|requests\.sweep|usenet\.health|wanted\.(cutoff|missing|rss))$/
/** A title that the TMDB stub answers and no library holds. */
const ONLINE = /^Dune/

export default async function acquisition(t) {
  const { open, app, expect, step, evidence, saveJson, api, restartMoss, state } = t
  if (!state.fresh) throw new Error('this journey needs a fresh install: `stop`, then `launch --fresh`')

  const serverSays = async () => (await (await fetch(`${state.mossUrl}/api/v1/server`)).json()).acquisition
  if (await serverSays() !== false) throw new Error('acquisition is already on. A failed drive left it so: `stop`, then `launch --fresh`')

  const desktop = await open('admin', { phone: false })
  // Every acquisition request that the web app sends. Off must mean that it does not even ask.
  const asked = []
  const listen = (page) => page.on('request', (r) => {
    const path = new URL(r.url()).pathname
    if (ROUTES.some((route) => path === route || path.startsWith(`${route}/`)) || path === ONLINE_SEARCH || /^\/api\/v1\/titles\/[^/]+\/acquisition/.test(path)) asked.push(`${r.method()} ${path}`)
  })
  listen(desktop)

  /** A new load, so that the page has the running server's answer and nothing from the state before it. */
  const visit = async (page, route) => {
    await page.goto('about:blank')
    await page.goto(app(route))
  }

  /** The switch in Settings, General, Acquisition. Saves; the state changes at the next start. */
  const flip = async (id, to) => {
    await visit(desktop, '/admin/settings')
    const section = desktop.locator('section').filter({ has: desktop.getByRole('heading', { name: 'Acquisition', exact: true }) }).last()
    const before = await serverSays()
    await expect(section.getByRole('switch')).toBeChecked({ checked: !to })
    await section.getByRole('switch').click()
    await expect(section.getByRole('switch')).toBeChecked({ checked: to })
    await expect(section.getByText('Restart Needed')).toBeVisible()
    await expect(section.getByText('Saved')).toBeVisible()
    await evidence(desktop, `${id}.saved`)
    const saved = (await (await api()).get('/api/v1/admin/config')).items.find((i) => i.key === SETTING)
    saveJson(`${id}.setting`, saved)
    expect(saved).toMatchObject({ value: String(to), restart_required: true })
    expect(await serverSays(), 'the running server does not change before the restart').toBe(before)
    await expect(desktop.getByRole('link', { name: 'Requests', exact: true })).toHaveCount(before ? 1 : 0)
    await restartMoss()
  }

  /** Everything that must be true in one state, for the label `id`. */
  const check = async (id, on) => {
    const word = on ? 'on' : 'off'
    step(`${id}: the server runs with acquisition ${word}`)
    expect(await serverSays()).toBe(on)
    const admin = await api()
    const status = Object.fromEntries(await Promise.all([...ROUTES, ...LIBRARY_ROUTES].map(async (r) => [r, await admin.status(r)])))
    const schedules = (await admin.get('/api/v1/admin/schedules')).items.map((s) => s.id)
    saveJson(`${id}.server`, { status, schedules })
    for (const r of ROUTES) expect(status[r], r).toBe(on ? 200 : 404)
    for (const r of LIBRARY_ROUTES) expect(status[r], r).toBe(200)
    expect(await admin.status(`${ONLINE_SEARCH}?q=dune`), ONLINE_SEARCH).toBe(on ? 200 : 404)
    expect(schedules.filter((s) => SCHEDULES.test(s)).length > 0, `acquisition schedules: ${schedules}`).toBe(on)

    asked.length = 0
    step(`${id}: the admin portal ${on ? 'has' : 'does not have'} the acquisition pages`)
    await visit(desktop, '/admin/dashboard')
    await expect(desktop.getByRole('heading', { name: 'Dashboard', level: 1 })).toBeVisible()
    await expect(desktop.getByRole('link', { name: 'Library', exact: true }).first()).toBeVisible()
    for (const name of NAV) await expect(desktop.getByRole('link', { name, exact: true })).toHaveCount(on ? 1 : 0)
    await evidence(desktop, `${id}.nav`)
    for (const route of PAGES) {
      await visit(desktop, `/admin/${route}`)
      const missing = desktop.getByText('Not Found', { exact: true }).first()
      if (on) {
        await expect(desktop.getByRole('heading', { name: { requests: 'Requests', releases: 'Releases', download: 'Download' }[route.split('/')[0]], level: 1 }), route).toBeVisible()
        await expect(missing, route).toBeHidden()
      } else await expect(missing, route).toBeVisible()
    }
    const libraries = (await admin.get('/api/v1/libraries')).items
    const titleOf = async (kind, title) => (await admin.get(`/api/v1/libraries/${libraries.find((l) => l.kind === kind).id}/titles`)).items.find((i) => !title || i.title === title).id
    for (const [kind, search, monitoring] of [['movies', 'Search Movie', 'Monitoring'], ['shows', 'Search Monitored', 'Series Monitoring']]) {
      step(`${id}: the ${kind} title menu and Edit dialog`)
      await visit(desktop, `/title/${await titleOf(kind)}`)
      await desktop.getByRole('button', { name: /^More/ }).first().click()
      const item = (name) => desktop.getByRole('menuitem', { name, exact: true })
      await expect(item('Edit')).toBeVisible()
      for (const name of [search, monitoring]) await expect(item(name)).toHaveCount(on ? 1 : 0)
      await evidence(desktop, `${id}.${kind}-menu`)
      await item('Edit').click()
      const dialog = desktop.getByRole('dialog').last()
      await expect(dialog.getByText(/folder/i).first()).toBeVisible()
      await expect(dialog.getByRole('switch', { name: 'Monitored', exact: true })).toHaveCount(on ? 1 : 0)
      await expect(dialog.getByText('Quality Profile', { exact: true })).toHaveCount(on ? 1 : 0)
      await evidence(desktop, `${id}.${kind}-edit`)
    }

    for (const [who, phone] of [['viewer', false], ['admin', true]]) {
      const page = await open(who, { phone })
      listen(page)
      const label = `${who}${phone ? '-phone' : ''}`
      step(`${id}: ${label}, search ${on ? 'finds' : 'does not find'} a title no library has`)
      await visit(page, '/search?q=dune')
      const online = page.getByRole('region', { name: 'Not in your library' })
      if (on) {
        await online.getByRole('button', { name: ONLINE }).first().click()
        const card = page.getByRole('dialog').last()
        await expect(card.getByText(ONLINE).first()).toBeVisible()
        await expect(card.getByRole('button', { name: /^Request/ }).first()).toBeVisible()
      } else {
        await expect(page.getByText('No library has a match.')).toBeVisible()
        await page.waitForLoadState('networkidle')
        await expect(online).toHaveCount(0)
        await expect(page.getByText(ONLINE)).toHaveCount(0)
      }
      await evidence(page, `${id}.search-${label}`)
      step(`${id}: ${label}, a series page lists ${on ? 'also' : 'no'} episodes that the server does not have`)
      await visit(page, `/title/${await titleOf('shows', 'Breaking Bad')}`)
      const episodes = page.getByRole('region', { name: 'Episodes' })
      await expect(episodes.locator('.td-count')).toHaveText(on ? /^([2-9]|\d\d) episodes$/ : '1 episode')
      await expect(episodes.getByText(/Not downloaded|Not monitored|^Airs/).first()).toBeVisible({ visible: on })
      await evidence(page, `${id}.episodes-${label}`)
      if (phone) {
        await visit(page, '/more/system')
        await expect(page.getByText('Dashboard', { exact: true })).toBeVisible()
        for (const name of NAV) await expect(page.getByRole('link', { name, exact: true }).or(page.getByRole('button', { name, exact: true }))).toHaveCount(on ? 1 : 0)
        await evidence(page, `${id}.system-phone`)
      } else {
        step(`${id}: a library title plays`)
        await visit(page, `/watch/${await titleOf('movies')}`)
        await expect.poll(() => page.evaluate(() => document.querySelector('video')?.currentTime ?? 0), { timeout: 30_000 }).toBeGreaterThan(1)
        await evidence(page, `${id}.watch`)
      }
      await page.context().close()
    }
    saveJson(`${id}.asked`, [...new Set(asked)])
    if (on) expect(asked.length, 'the listener sees acquisition requests').toBeGreaterThan(0)
    else expect(asked, 'the app asks for no acquisition data').toEqual([])
  }

  step('acq-default: a fresh install has acquisition off')
  await check('acq-default', false)

  step('acq-on: the switch and a restart turn it on')
  await flip('acq-on', true)
  await check('acq-on', true)

  step('acq-upgrade: with a download client and no choice made, the next start keeps it on')
  // The client is at a closed local port. It can reach no real account.
  const client = await (await api()).post('/api/v1/admin/download-clients', { name: 'Verify', kind: 'sabnzbd', host: '127.0.0.1', port: 9, secret: 'x', category: 'kownip' })
  await (await api()).patch('/api/v1/admin/config', { [SETTING]: null })
  await restartMoss()
  const kept = (await (await api()).get('/api/v1/admin/config')).items.find((i) => i.key === SETTING)
  saveJson('acq-upgrade.setting', kept)
  expect(await serverSays()).toBe(true)
  expect(kept.value).toBe('true')

  step('acq-off: the switch turns it off, also with a client saved')
  await flip('acq-off', false)
  await check('acq-off', false)
  await restartMoss()
  expect(await serverSays(), 'off stays off at the next start').toBe(false)

  step('acq-kept: turned on again, the download client is still there')
  await flip('acq-kept', true)
  const clients = (await (await api()).get('/api/v1/admin/download-clients')).items
  saveJson('acq-kept.clients', clients)
  expect(clients.map((c) => c.id)).toEqual([client.id])

  step('clean up: no client and no choice, so the install is off as it began')
  await (await api()).del(`/api/v1/admin/download-clients/${client.id}`)
  await (await api()).patch('/api/v1/admin/config', { [SETTING]: null })
  await restartMoss()
  expect(await serverSays()).toBe(false)
}
