// Feature map: features/title-truth.md. What a title page and Continue watching say: a film whose file is gone, a watched
// film that is played again, the season count, and a title that the person cannot open, the season a series opens on,
// and the seasons of a search card.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive title-truth   (and with --phone)
import { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, readdirSync, renameSync, rmSync } from 'node:fs'
import { dirname, join } from 'node:path'

const GONE = 'Gone Film'
const AGAIN = 'Again Film'
const SHOW = 'Breaking Bad' // search finds only titles that the provider knows
const SECONDS = 200

function clip(file, seconds) {
  if (existsSync(file)) return
  mkdirSync(dirname(file), { recursive: true })
  const made = spawnSync('ffmpeg', ['-y', '-v', 'error', '-f', 'lavfi', '-i', `testsrc2=size=640x360:rate=24:duration=${seconds}`,
    '-f', 'lavfi', '-i', `sine=frequency=330:duration=${seconds}`, '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '-g', '48', '-c:a', 'aac', file], { encoding: 'utf8' })
  if (made.status !== 0) throw new Error(`ffmpeg could not make ${file}: ${made.error?.message ?? made.stderr}`)
}

export default async function titleTruth({ page, open, app, expect, step, evidence, saveJson, api, restartMoss, state, phone }) {
  if (!state.fresh) throw new Error('precondition: use launch --fresh')
  const admin = await api('admin')
  const viewer = await api('viewer')
  const libs = (await admin.get('/api/v1/libraries')).items
  const lib = (name) => libs.find((l) => l.name === name)
  const film = (name) => join(state.root, 'films', `${name} (2021)`, `${name} (2021).mp4`)
  const aside = join(state.root, 'gone-film.mp4')
  if (existsSync(aside)) renameSync(aside, film(GONE))
  for (const name of [GONE, AGAIN]) clip(film(name), SECONDS)
  clip(join(state.root, 'shows', `${SHOW} (2008)`, 'Specials', `${SHOW} - S00E01.mp4`), 20)
  const scan = (name) => admin.post(`/api/v1/libraries/${lib(name).id}/scan`)
  await scan('Films')
  await scan('Shows')
  const find = async (where, title) => (await admin.get(`/api/v1/libraries/${lib(where).id}/titles`)).items.find((t) => t.title === title)
  const files = async (id) => (await admin.get(`/api/v1/movies/${id}`)).files.length
  await expect.poll(async () => { const t = [await find('Films', GONE), await find('Films', AGAIN)]; return t.every(Boolean) && (await files(t[0].id)) === 1 }, { timeout: 60_000 }).toBe(true)
  await expect.poll(async () => { const t = await find('Shows', SHOW); return t ? (await admin.get(`/api/v1/series/${t.id}`)).seasons.filter((x) => x.available_count > 0).length : 0 }, { timeout: 60_000 }).toBe(2)
  const [gone, again, show] = [await find('Films', GONE), await find('Films', AGAIN), await find('Shows', SHOW)]
  for (const t of [gone, again]) await viewer.del(`/api/v1/items/${t.id}/progress`).catch(() => {})

  // On a phone the title is a sheet over Home, which has a Play of its own.
  const title = phone ? page.getByRole('dialog').last() : page
  const row = page.locator('section').filter({ has: page.getByRole('heading', { name: 'Continue watching' }) })
  const inRow = async () => (await viewer.get('/api/v1/continue-watching')).items.map((i) => i.title)
  const home = async () => { await page.goto(app('/')); await page.reload(); await expect(page.getByRole('heading', { name: 'Just added' })).toBeVisible({ timeout: 30_000 }) }
  const at = async (id) => { await page.goto(app(`/title/${id}`)); await page.reload() }

  // --- a film whose file is gone ---
  await viewer.put(`/api/v1/items/${gone.id}/progress`, { position_ms: 60_000, duration_ms: SECONDS * 1000 })
  await home()
  await expect(row.getByText(GONE).first()).toBeVisible()
  await evidence(page, 'tt-start')
  step('tt-start: the started film is in Continue watching')

  renameSync(film(GONE), aside)
  await scan('Films')
  await expect.poll(inRow, { timeout: 60_000 }).not.toContain(GONE)
  await home()
  await expect(row.getByText(GONE)).toHaveCount(0)
  await evidence(page, 'tt-gone.home')
  if (await viewer.status(`/api/v1/items/${gone.id}`) === 200) {
    await at(gone.id)
    await expect(title.getByText('This film has no file on the server, so it cannot be played.')).toBeVisible()
    await expect(title.getByRole('button', { name: /^(Play|Resume)\b/ })).toHaveCount(0)
    await evidence(page, 'tt-gone.title')
  } else throw new Error('the film is gone from the catalog with its file')
  step('tt-gone: not in Continue watching, and the page says why there is no Play')

  renameSync(aside, film(GONE))
  await scan('Films')
  await expect.poll(inRow, { timeout: 60_000 }).toContain(GONE)
  await at(gone.id)
  await expect(title.getByRole('button', { name: /^(Play|Resume)\b/ }).first()).toBeVisible()
  await expect(title.getByText(/2m left|2 min left|3 min left/).first()).toBeVisible()
  await evidence(page, 'tt-back')
  step('tt-back: the film is back at its place')

  // --- a watched film is played again ---
  await viewer.put(`/api/v1/items/${again.id}/progress`, { position_ms: SECONDS * 1000, duration_ms: SECONDS * 1000, watched: true })
  await at(again.id)
  const mark = title.getByRole('button', { name: 'Set Unwatched' }).first()
  await expect(mark).toBeVisible()
  await title.getByRole('button', { name: /^Play\b/ }).first().click()
  const video = page.locator('[data-mode] video')
  await expect.poll(() => video.evaluate((v) => v.currentTime).catch(() => 0), { timeout: 60_000 }).toBeGreaterThan(3)
  // Back leaves the film playing in the corner; Close ends it.
  await page.goBack()
  await page.getByRole('button', { name: 'Close', exact: true }).last().click()
  await expect.poll(async () => (await viewer.get(`/api/v1/items/${again.id}/progress`)).replay, { timeout: 20_000 }).toBe(true)
  const progress = await viewer.get(`/api/v1/items/${again.id}/progress`)
  saveJson('tt-replay', progress)
  expect(progress.watched).toBe(true)
  expect(progress.position_ms).toBeLessThan(10_000)
  expect(await inRow()).not.toContain(AGAIN)
  await at(again.id)
  await expect(mark).toBeVisible()
  await expect(title.getByRole('button', { name: 'Play from beginning' }).first()).toBeVisible()
  await evidence(page, 'tt-replay.title')
  await home()
  await expect(row.getByText(AGAIN)).toHaveCount(0)
  await viewer.put(`/api/v1/items/${again.id}/progress`, { position_ms: 50_000, duration_ms: SECONDS * 1000 })
  await home()
  await expect(row.getByText(AGAIN).first()).toBeVisible()
  await evidence(page, 'tt-replay.home')
  step('tt-replay: still watched after some seconds, and in Continue watching only further in')

  // --- the season count, and no 404 ---
  const answers = []
  page.on('response', (r) => { const u = new URL(r.url()); if (u.pathname.startsWith('/api/')) answers.push([r.status(), r.request().method(), u.pathname]) })
  await at(show.id)
  await expect(title.getByText('1 season').first()).toBeVisible()
  await expect(title.getByText('2 seasons')).toHaveCount(0)
  await evidence(page, 'tt-seasons.title')
  await page.waitForLoadState('networkidle')
  const lookups = answers.filter(([, , path]) => /^\/api\/v1\/(movies|series|episodes|items)\//.test(path) && !path.endsWith('/progress'))
  saveJson('tt-quiet', answers)
  expect(lookups.length).toBeGreaterThan(0)
  expect(lookups.filter(([status]) => status === 404)).toEqual([])
  step('tt-quiet: opening a series asks for nothing that is not there')
  // --- a title that the person cannot open ---
  const me = await viewer.get('/api/v1/auth/me')
  await admin.put(`/api/v1/admin/users/${me.id}/libraries`, { library_ids: [lib('Films').id] })
  try {
    const other = await open('viewer', { phone })
    await other.goto(app('/'))
    await expect(other.getByRole('heading', { name: 'Just added' })).toBeVisible({ timeout: 30_000 })
    await other.goto(app(`/title/${show.id}`))
    await expect(other.getByRole('heading', { name: 'Title not found' })).toBeVisible()
    await expect(other.getByText('your account cannot open its library')).toBeVisible()
    await expect(other.locator('main')).toHaveCount(1)
    await evidence(other, 'tt-refused')
  } finally {
    await admin.put(`/api/v1/admin/users/${me.id}/libraries`, { library_ids: libs.map((l) => l.id) })
  }
  step('tt-refused: one message in one frame')

  // --- the same count on the search card ---
  // The card reads the provider's guide, which needs acquisition on. The stub's guide has one season:
  // the specials, which the library has, and a second season, which it does not have, are put in here.
  const SETTING = 'KOWNIP_ACQUISITION_ENABLED'
  await admin.patch('/api/v1/admin/config', { [SETTING]: 'true' })
  await restartMoss()
  try {
    const seeker = await open('admin', { phone })
    await seeker.route('**/api/v1/metadata/*/details', async (route) => {
      const answer = await route.fetch()
      const body = await answer.json()
      saveJson('tt-seasons.details', body)
      await route.fulfill({ response: answer, json: { ...body, seasons: [{ ...body.seasons[0], number: 0, name: 'Specials' }, ...body.seasons, { ...body.seasons[0], number: 7, name: 'Season 7' }] } })
    })
    await seeker.goto(app(`/search?q=${encodeURIComponent(SHOW)}`))
    await seeker.getByRole('main').getByText(SHOW, { exact: true }).first().click()
    const card = seeker.getByRole('dialog').last()
    await expect(card.getByText(/2 seasons/).first()).toBeVisible()
    await expect(card.getByText('Specials').first()).toBeVisible()
    await expect(card.getByText(/3 seasons/)).toHaveCount(0)
    await evidence(seeker, 'tt-seasons.card')

    // --- a season that the library does not have ---
    const asked = []
    seeker.on('response', (r) => { const { pathname } = new URL(r.url()); if (/\/series\/[^/]+\/seasons\//.test(pathname)) asked.push([r.status(), pathname]) })
    await card.getByRole('button', { name: 'Show Season 7' }).click()
    await expect(card.getByRole('button', { name: 'Hide Season 7' })).toBeVisible()
    await card.getByRole('button', { name: 'Show Season 1' }).click()
    await expect(card.getByText('In your library', { exact: true })).toBeVisible()
    await card.getByRole('button', { name: 'Hide Season 7' }).scrollIntoViewIfNeeded()
    await evidence(seeker, 'tt-unheld')
    saveJson('tt-unheld', asked)
    expect(asked).toEqual([[200, `/api/v1/series/${show.id}/seasons/1`]])
    step('tt-unheld: the card asks only for the season that the library has')

    // --- a series that has files of a later season only ---
    const folder = join(state.root, 'shows', `${SHOW} (2008)`)
    const away = join(state.root, 'away')
    const later = join(folder, 'Season 02', `${SHOW} - S02E01.mp4`)
    const boss = await api('admin')
    const held = async () => (await boss.get(`/api/v1/series/${show.id}`)).seasons.filter((x) => x.available_count > 0).map((x) => x.number)
    const rescan = () => boss.post(`/api/v1/libraries/${lib('Shows').id}/scan`)
    clip(later, 20)
    mkdirSync(away, { recursive: true })
    const moved = readdirSync(folder).filter((name) => /^(Season 0?1|Specials)$/.test(name))
    for (const name of moved) renameSync(join(folder, name), join(away, name))
    try {
      await rescan()
      await expect.poll(held, { timeout: 60_000 }).toEqual([2])
      const later = await open('admin', { phone })
      const sheet = phone ? later.getByRole('dialog').last() : later
      await later.goto(app(`/title/${show.id}`))
      await expect(sheet.getByRole('button', { name: 'Play S2·E1' }).first()).toBeVisible()
      await expect(sheet.getByRole('button', { name: /^Season 2\b/, pressed: true })).toBeVisible()
      await expect(sheet.getByRole('button', { name: /^Season 1\b/, pressed: false })).toBeVisible()
      await evidence(later, 'tt-later')
      saveJson('tt-later', await boss.get(`/api/v1/series/${show.id}/episodes`))
    } finally {
      for (const name of moved) renameSync(join(away, name), join(folder, name))
      rmSync(join(folder, 'Season 02'), { recursive: true })
      await rescan()
      await expect.poll(held, { timeout: 60_000 }).toEqual([0, 1])
    }
    step('tt-later: the page opens on the season that has files, with its Play')
  } finally {
    await (await api('admin')).patch('/api/v1/admin/config', { [SETTING]: null })
    await restartMoss()
  }
  step('tt-seasons: Specials are not counted on the title page and on the search card')
}
