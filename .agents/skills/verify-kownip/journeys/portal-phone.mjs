// Feature map: features/portal-phone.md. The admin portal on phones and small tablets: a turn of the phone keeps typed text and
// open dialogs, every page of a section can be reached, nothing lies over something else, and Back closes an open menu first.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive portal-phone
const UPRIGHT = { width: 390, height: 844 }
const SIDEWAYS = { width: 844, height: 390 }
const SMALL = { width: 320, height: 568 }

/** Text that lies over other text, or that runs out of the window or of its card, under `root`. */
function badText(root) {
  const lines = []
  for (const el of document.querySelectorAll(root)) {
    const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT)
    for (let node = walk.nextNode(); node; node = walk.nextNode()) {
      const text = node.textContent.trim()
      if (!text || !node.parentElement.checkVisibility() || node.parentElement.closest('.sr, .sr-only, .ins-sr, option, [aria-hidden="true"]')) continue
      const range = document.createRange()
      range.selectNodeContents(node)
      const card = node.parentElement.closest('.ins-card, .settings-card, .kow-folder, .drawer')?.getBoundingClientRect()
      for (const box of range.getClientRects()) if (box.width > 1) lines.push({ text, node, box, right: Math.min(innerWidth, card?.right ?? innerWidth) })
    }
  }
  const out = lines.filter((l) => l.box.right > l.right + 0.5).map((l) => `past the edge: ${l.text.slice(0, 40)}`)
  lines.forEach((a, i) => lines.slice(i + 1).forEach((b) => {
    if (a.node === b.node) return
    const x = Math.min(a.box.right, b.box.right) - Math.max(a.box.left, b.box.left)
    const y = Math.min(a.box.bottom, b.box.bottom) - Math.max(a.box.top, b.box.top)
    if (x > 2 && y > 6) out.push(`"${a.text.slice(0, 30)}" over "${b.text.slice(0, 30)}"`)
  }))
  return out
}
/** The labels of the open folder that end in "…". */
const cutLabels = () => [...document.querySelectorAll('.kow-folder-label')].filter((l) => l.clientWidth > 1 && l.scrollWidth > l.clientWidth).map((l) => l.textContent)

export default async function portalPhone({ page: viewer, open, app, api, expect, step, evidence, restartMoss, saveJson }) {
  let admin = await api('admin')
  const users = (await admin.get('/api/v1/admin/users')).items
  const me = users.find((u) => !u.is_admin)

  step('pp-data: a play of the viewer, a live and a revoked access key, acquisition on')
  const films = (await admin.get('/api/v1/libraries')).items.find((l) => l.kind === 'movies')
  const movie = (await admin.get(`/api/v1/libraries/${films.id}/titles`)).items.find((i) => i.title === 'Test Movie')
  const played = async () => (await admin.get(`/api/v1/admin/insights/history?user_id=${me.id}`)).items.some((s) => s.watch_ms > 0)
  if (!await played()) {
    await viewer.goto(app(`/title/${movie.id}`))
    await viewer.getByRole('button', { name: /^(Play|Resume|Continue|Watch again)/ }).first().click()
    await expect.poll(played, { timeout: 90_000, intervals: [3000] }).toBe(true)
  }
  await viewer.close()
  await admin.patch('/api/v1/admin/config', { KOWNIP_ACQUISITION_ENABLED: 'true' })
  await restartMoss()
  admin = await api('admin')

  const page = await open('admin', { phone: true })
  // Through an empty page, so that no form with changes asks before it goes.
  const at = async (route, size) => { await page.goto('about:blank'); await page.setViewportSize(size); await page.goto(app(route)) }
  /** A sheet, a menu or a folder is at rest: its scripted slide has ended, and no CSS animation runs. */
  const settled = async () => {
    await page.waitForTimeout(700)
    await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => {}))).then(() => {}))
  }
  const turn = async () => { for (const size of [SIDEWAYS, UPRIGHT]) { await page.setViewportSize(size); await settled() } }
  const dialog = (name) => page.getByRole('dialog', { name })

  await at('/admin/security/keys', UPRIGHT)
  await expect(page.getByRole('button', { name: 'New access key' }).first()).toBeVisible()
  await page.waitForLoadState('networkidle')
  for (const name of ['Jellyfin in the living room', 'Old player']) {
    if (await page.getByText(name, { exact: true }).count()) continue
    await page.getByRole('button', { name: 'New access key' }).first().click()
    const form = dialog('New access key')
    await form.getByLabel('Name').fill(name)
    await form.getByLabel('User').selectOption({ index: 1 })
    if (name === 'Old player') {
      step('pp-turn-key: New access key keeps its text')
      await turn()
      await expect(form.getByLabel('Name')).toHaveValue(name)
      await evidence(page, 'pp-turn-key')
    }
    await form.getByRole('button', { name: 'Make key' }).click()
    await page.getByRole('button', { name: 'Close' }).last().click()
    await settled()
  }
  if (!await page.locator('.keys-table .pill', { hasText: 'Revoked' }).count()) {
    await page.getByRole('button', { name: 'Actions for Old player' }).click()
    await page.getByRole('menuitem', { name: 'Revoke' }).click()
    await page.getByRole('alertdialog').getByRole('button', { name: 'Revoke' }).click()
    await expect(page.locator('.keys-table .pill', { hasText: 'Revoked' })).toBeVisible()
  }

  step('pp-turn-provider: Add sign-in provider keeps its text')
  await at('/admin/security/signin', UPRIGHT)
  await page.getByRole('button', { name: 'Add provider' }).click()
  await dialog('Add sign-in provider').getByLabel('Issuer URL').fill('https://id.example.com')
  await page.setViewportSize(SIDEWAYS)
  await settled()
  await expect(dialog('Add sign-in provider').getByLabel('Issuer URL')).toHaveValue('https://id.example.com')
  await evidence(page, 'pp-turn-provider-sideways')
  await page.setViewportSize(UPRIGHT)
  await settled()
  await expect(dialog('Add sign-in provider').getByLabel('Issuer URL')).toHaveValue('https://id.example.com')

  step('pp-choices: the choices for new accounts are whole')
  for (const size of [UPRIGHT, SMALL]) {
    await page.setViewportSize(size)
    const choices = dialog('Add sign-in provider').getByRole('radiogroup', { name: 'New accounts' })
    await choices.scrollIntoViewIfNeeded()
    await settled()
    expect(await choices.locator('.kow-choice-label').evaluateAll((all) => all.filter((l) => l.scrollWidth > l.clientWidth).length)).toBe(0)
    await evidence(page, `pp-choices-${size.width}`)
  }

  step('pp-turn-drafts: a typed setting is kept')
  for (const [route, field] of [['/admin/library/settings/naming', 'input:not([type=checkbox]):not([type=radio]), textarea'], ['/admin/library/settings/sharing', 'input:not([type=checkbox]):not([type=radio]), textarea']]) {
    await at(route, UPRIGHT)
    const input = page.locator('.kow-folder-body').locator(field).filter({ visible: true }).first()
    await input.fill('7')
    await turn()
    await expect(page.locator('.kow-folder-body').locator(field).filter({ visible: true }).first(), route).toHaveValue('7')
    await evidence(page, `pp-turn${route.replaceAll('/', '-')}`)
  }

  step('pp-turn-sections: a dialog in sections keeps its text')
  await at('/admin/library', UPRIGHT)
  await page.getByRole('button', { name: 'Actions for Films' }).click()
  await page.getByRole('menuitem', { name: 'Edit library' }).click()
  const edit = page.getByRole('dialog', { name: /Edit/ })
  await edit.getByLabel('Name').first().fill('Films on the shelf')
  await settled()
  await evidence(page, 'pp-sections-upright')
  await page.setViewportSize(SIDEWAYS)
  await settled()
  await evidence(page, 'pp-sections-sideways')
  await expect(edit.getByLabel('Name').first()).toHaveValue('Films on the shelf')

  step('pp-pages: every page of a section can be reached where the rail is a bottom bar, and the rail lists them above it')
  for (const size of [SMALL, UPRIGHT, { width: 761, height: 900 }, { width: 820, height: 1180 }, SIDEWAYS, { width: 860, height: 900 }]) {
    for (const [route, list, names] of [['/admin/download', 'Queue pages', ['Queue', 'History', 'Blocklist', 'Indexers', 'Clients']], ['/admin/requests', 'Requests pages', ['Requests', 'Issues', 'Profiles', 'Formats', 'Quality']]]) {
      await at(route, size)
      for (const name of names) {
        await page.getByRole('tablist', { name: list }).getByRole('tab', { name, exact: true }).click()
        await expect(page.getByRole('tablist', { name: list }).getByRole('tab', { name, exact: true, selected: true })).toBeInViewport({ ratio: 0.9 })
        await expect(page.getByRole('tablist'), 'one row of page tabs').toHaveCount(1)
      }
      await settled()
      await evidence(page, `pp-pages-${size.width}-${list.split(' ')[0].toLowerCase()}`)
    }
  }
  const wide = await open('admin', { viewport: { width: 1400, height: 900 } })
  await wide.goto(app('/admin/download/clients'))
  await expect(wide.getByRole('tablist', { name: 'Downloads pages' })).toBeVisible()
  await expect(wide.getByRole('tablist', { name: 'Queue pages' })).toHaveCount(0)
  await evidence(wide, 'pp-pages-1400')

  step('pp-requests: the cells of a user\'s requests have their own places')
  const request = (id, over) => ({ id, user_id: me.id, requested_by: 'V', metadata_id: id, title: 'La Jetée', year: 1962, kind: 'movie', library_id: films.id, title_id: null, profile_id: 'p', season: null, episodes: [], state: 'cancelled', reason: null, grab_id: null, approved_by: null, searched_at: null, created_at: '2026-12-16T14:27:00Z', updated_at: new Date().toISOString(), options: {}, searching: false, job_id: null, episodes_total: null, episodes_covered: null, next_search_at: null, ...over })
  // moss makes this state only after a real grab, so its answer is written here.
  await page.route(/\/api\/v1\/requests\?/, (route) => route.fulfill({ json: { total: 2, items: [request('a'), request('b', { reason: 'the film was deleted from the library by Admin on 2026-12-23', grab_id: 'g', job_id: '7' })] } }))
  for (const width of [320, 360, 390, 844, 820]) {
    await at(`/admin/users/${me.id}?tab=downloads`, { width, height: 844 })
    await expect(page.getByText('the film was deleted', { exact: false })).toBeVisible()
    await page.getByText('the film was deleted', { exact: false }).scrollIntoViewIfNeeded()
    await settled()
    await evidence(page, `pp-requests-${width}`)
    expect(await page.evaluate(badText, '.usr-requests'), `requests at ${width}`).toEqual([])
  }

  step('pp-playback: the list of plays keeps inside its card')
  // One play answers as 559 on 12 pages, so that the pager shows.
  await page.route(/\/api\/v1\/admin\/insights\/history/, async (route) => {
    const answer = await route.fetch()
    const body = await answer.json()
    saveJson('pp-history', body)
    await route.fulfill({ json: { ...body, total: 559, items: Array.from({ length: 5 }, (_, i) => ({ ...body.items[0], session_id: `s${i}` })) } })
  })
  for (const width of [320, 341, 390, 820]) {
    await at('/admin/playback', { width, height: 844 })
    const next = page.getByRole('button', { name: /^Next/ })
    await expect(next).toBeVisible()
    await settled()
    await evidence(page, `pp-playback-${width}`)
    expect(await page.evaluate(badText, '.ins-panel'), `playback at ${width}`).toEqual([])
    await next.scrollIntoViewIfNeeded()
    await expect(next).toBeInViewport({ ratio: 1 })
    await evidence(page, `pp-playback-${width}-end`)
  }

  step('pp-keys: the two dates of a key are apart')
  for (const width of [320, 374, 390, 820]) {
    await at('/admin/security/keys', { width, height: 844 })
    await expect(page.locator('.keys-table .pill', { hasText: 'Revoked' })).toBeVisible()
    await settled()
    await page.getByText('Old player').scrollIntoViewIfNeeded()
    await evidence(page, `pp-keys-${width}`)
    expect(await page.evaluate(badText, '.keys-table'), `keys at ${width}`).toEqual([])
  }

  step('pp-labels: no folder tab label is cut at 320')
  for (const route of ['/admin/security/signin', '/admin/security/apps', '/admin/security/keys', '/admin/library/settings', '/admin/library/settings/naming', '/admin/library/settings/sharing', '/admin/playback/settings', '/admin/settings', '/admin/logs', '/preferences/player', '/preferences/appearance']) {
    await at(route, SMALL)
    await settled()
    expect(await page.evaluate(cutLabels), route).toEqual([])
    await evidence(page, `pp-labels${route.replaceAll('/', '-')}`)
  }

  step('pp-sentence: the full stop follows its link')
  await at('/admin/security/signin', UPRIGHT)
  const link = page.getByRole('link', { name: 'Set the public URL' })
  await expect(link).toBeVisible()
  expect(await link.evaluate((a) => {
    const stop = document.createRange()
    stop.selectNodeContents(a.nextSibling)
    return Math.abs(stop.getBoundingClientRect().bottom - [...a.getClientRects()].at(-1).bottom) < 4
  })).toBe(true)

  step('pp-back: on touch Back closes the open menu, then leaves the page')
  for (const size of [UPRIGHT, SIDEWAYS]) {
    await at('/admin/dashboard', size)
    await page.goto(app('/admin/users'))
    const more = page.getByRole('button', { name: /^Actions for/ }).first()
    await more.click()
    await expect(page.getByRole('menu')).toBeVisible()
    await settled()
    await evidence(page, `pp-back-${size.width}-open`)
    await page.goBack()
    await expect(page.getByRole('menu')).toHaveCount(0)
    await expect(page).toHaveURL(/#\/admin\/users$/)
    await evidence(page, `pp-back-${size.width}-closed`)
    // A menu that closes by itself, and one that opens a dialog, leave no step behind.
    await more.click()
    await page.keyboard.press('Escape')
    await settled()
    await page.goBack()
    await expect(page).toHaveURL(/#\/admin\/dashboard$/)
  }
  await at('/admin/dashboard', UPRIGHT)
  await page.goto(app('/admin/library'))
  await page.getByRole('button', { name: 'Actions for Films' }).click()
  await page.getByRole('menuitem', { name: 'Edit library' }).click()
  await settled()
  await page.goBack()
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await expect(page).toHaveURL(/#\/admin\/library$/)
  await settled()
  await page.goBack()
  await expect(page).toHaveURL(/#\/admin\/dashboard$/)

  step('pp-back-player: Back closes the settings of the player, and the player stays')
  await at(`/title/${movie.id}`, SIDEWAYS)
  await page.getByRole('button', { name: /^(Play|Resume|Continue|Watch again)/ }).first().click()
  const settings = page.getByRole('button', { name: 'Playback settings' })
  await expect(page.locator('.pl[data-mode="full"]')).toBeVisible()
  await expect(async () => {
    if (!await settings.isVisible()) await page.locator('.pl').tap({ position: { x: 400, y: 120 } })
    await settings.click({ timeout: 1500 })
    await expect(page.getByRole('dialog', { name: 'Playback settings' })).toBeVisible({ timeout: 1500 })
  }).toPass({ timeout: 30_000 })
  await settled()
  await evidence(page, 'pp-back-player-open')
  // The address follows the film also under the menu, and keeps the place when Back closes the menu.
  const place = () => page.evaluate(() => Number(new URLSearchParams(location.hash.split('?')[1]).get('t')))
  await page.locator('.pl video').evaluate((v) => { v.pause(); v.currentTime = 11 })
  await expect.poll(place).toBeGreaterThanOrEqual(11_000)
  await page.goBack()
  await expect(page.getByRole('dialog', { name: 'Playback settings' })).toHaveCount(0)
  await expect(page.locator('.pl[data-mode="full"]')).toBeVisible()
  await expect.poll(place).toBeGreaterThanOrEqual(11_000)
  await evidence(page, 'pp-back-player-closed')

  step('pp-turn-party: the Watch Party panel of the player keeps a typed code when the phone turns, and Back closes it')
  const party = page.getByRole('button', { name: /^Watch Party/ })
  const typed = page.getByRole('textbox', { name: 'Join with a code' })
  await expect(async () => {
    if (!await party.isVisible()) await page.locator('.pl').tap({ position: { x: 400, y: 120 } })
    await party.click({ timeout: 1500 })
    await page.getByRole('button', { name: 'Join with code' }).click({ timeout: 1500 })
  }).toPass({ timeout: 30_000 })
  await typed.fill('ABC123')
  await page.setViewportSize(UPRIGHT)
  await settled()
  await expect(typed).toHaveValue('ABC123')
  await evidence(page, 'pp-turn-party-upright')
  await page.setViewportSize(SIDEWAYS)
  await settled()
  await expect(typed).toHaveValue('ABC123')
  await page.goBack()
  await expect(typed).toHaveCount(0)
  await expect(page.locator('.pl[data-mode="full"]')).toBeVisible()

  step('pp-back-mouse: with a mouse a menu makes no history entry')
  await wide.goto(app('/admin/dashboard'))
  await wide.goto(app('/admin/users'))
  const before = await wide.evaluate(() => history.length)
  await wide.getByRole('button', { name: /^Actions for/ }).first().click()
  await expect(wide.getByRole('menu')).toBeVisible()
  expect(await wide.evaluate(() => history.length)).toBe(before)
  await evidence(wide, 'pp-back-mouse-1400')
  await wide.goBack()
  await expect(wide).toHaveURL(/#\/admin\/dashboard$/)
}
