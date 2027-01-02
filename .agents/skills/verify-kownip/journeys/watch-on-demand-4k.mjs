// Feature map: features/watch-on-demand-4k.md. A new server gets a 4K film by a request, imports it on demand
// (nothing on disk), and the film plays and seeks in the browser.
// Run after `launch --usenet`: node <skill>/bin/verify-kownip.mjs drive watch-on-demand-4k
// Each drive takes a 4K film that no earlier drive used (films-4k.json, bin/rotation.mjs) and first deletes the film of
// the previous drive in this run. VERIFY_MOVIE and VERIFY_MOVIE_QUERY choose a film by hand instead.
import { readdirSync } from 'node:fs'
import { join } from 'node:path'
import { pickFilm, recordOutcome } from '../bin/rotation.mjs'

const FEATURE = 'watch-on-demand-4k'
const PROFILE = 'Ultra-HD'
const LIBRARY = 'Movies 4K'
const GRAB_MINUTES = 20

export default async function watchOnDemand4k({ page, open, app, expect, step, evidence, saveJson, api, state, evidenceDir }) {
  if (!state.usenet) throw new Error('this journey needs `launch --usenet` (a Usenet client and indexers)')
  const admin = await api('admin')
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

  step('rot-cleanup: delete what an earlier drive in this run added to Movies 4K (titles with their files, open grabs and requests)')
  const lib = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === LIBRARY)
  const deleted = []
  for (const r of (await admin.get('/api/v1/requests')).items.filter((r) => r.library_id === lib.id)) {
    if (r.grab_id) await admin.del(`/api/v1/admin/grabs/${r.grab_id}?blocklist=none&removal=remove`).catch(() => {}) // a closed grab is 409
    if (['pending', 'wanted', 'grabbed'].includes(r.state)) await admin.del(`/api/v1/requests/${r.id}`)
  }
  for (const t of (await admin.get(`/api/v1/libraries/${lib.id}/titles`)).items) {
    await admin.del(`/api/v1/admin/movies/${t.id}?delete_files=true`)
    deleted.push(t.title)
  }
  saveJson('rot-cleanup', { deleted })

  const film = process.env.VERIFY_MOVIE ? { title: process.env.VERIFY_MOVIE, query: process.env.VERIFY_MOVIE_QUERY ?? process.env.VERIFY_MOVIE }
    : pickFilm(FEATURE, state.run ?? evidenceDir)
  const MOVIE = film.title.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const QUERY = film.query
  step(`rot-pick: this drive's film is ${film.title}${film.year ? ` (${film.year})` : ''}`)
  saveJson('rot-pick', film)
  // A failure is triaged: release/indexer when no release was found or the grab failed in the download; product otherwise.
  let side = 'product'
  try {

  step('add-request: as the admin, request the film in the Ultra-HD profile from its search card')
  const adminPage = await open('admin')
  const online = adminPage.waitForResponse((r) => r.url().includes('/api/v1/search/online') && r.ok(), { timeout: 30_000 })
  await adminPage.goto(app(`/search?q=${encodeURIComponent(QUERY)}`))
  await online
  const notOwned = adminPage.getByRole('region', { name: 'Not in your library' })
  await notOwned.getByRole('button', { name: new RegExp(`^${MOVIE}(?![:\\w])`) }).first().click()
  const card = adminPage.getByRole('dialog', { name: new RegExp(MOVIE) })
  await expect(card).toBeVisible()
  await card.getByRole('button', { name: 'Choose Quality' }).click()
  const form = adminPage.getByRole('dialog', { name: 'Request Movie' })
  await expect(form).toBeVisible()
  await form.getByRole('button', { name: /^quality profile:/ }).click()
  await adminPage.getByRole('menuitemradio', { name: PROFILE }).click()
  await expect(form.getByRole('button', { name: `Quality Profile: ${PROFILE}` })).toBeVisible()
  // One library fits a film here, so the field is a static group, not a menu button.
  await expect(form.getByLabel(`Library: ${LIBRARY}`)).toBeVisible()
  await evidence(adminPage, 'add-request-form')
  const [created] = await Promise.all([
    adminPage.waitForResponse((r) => r.url().endsWith('/api/v1/requests') && r.request().method() === 'POST'),
    form.getByRole('button', { name: 'Request', exact: true }).click(),
  ])
  if (!created.ok()) throw new Error(`POST /api/v1/requests: ${created.status()} ${await created.text()}`)
  const request = await created.json()
  saveJson('add-request', request)

  step(`add-import: moss searches, grabs and imports the film on demand (at most ${GRAB_MINUTES} min)`)
  let grab
  for (const end = Date.now() + GRAB_MINUTES * 60_000; Date.now() < end; await sleep(5000)) {
    const grabs = (await admin.get(`/api/v1/admin/grabs?request=${encodeURIComponent(request.id)}`)).items
    grab = grabs.find((g) => g.state === 'imported') ?? grabs[0]
    if (grab?.state === 'imported') break
    if (grab && ['failed', 'import_failed', 'lost', 'removed'].includes(grab.state)) break
  }
  saveJson('add-import.grab', grab ?? null)
  if (grab && (['failed', 'lost'].includes(grab.state) || ['grabbed', 'downloading'].includes(grab.state))) side = 'release/indexer'
  if (!grab) {
    // No grab: ask the indexers the same question with the request's profile (a search only, nothing is grabbed). If a
    // release fits, moss had one to take and did not: product. If none fits: release/indexer.
    const asked = await admin.post('/api/v1/admin/release-searches', { kind: 'movie', profile_id: request.profile_id, title: film.title, year: film.year }).catch((e) => ({ error: String(e) }))
    const fits = (asked.releases ?? []).filter((x) => !(x.rejections ?? []).length).map((x) => x.title)
    const now = (await admin.get('/api/v1/requests')).items.find((r) => r.id === request.id)
    const job = now?.job_id ? await admin.get(`/api/v1/jobs/${now.job_id}`).catch(() => null) : null // its search: wanted, searched, grabbed
    saveJson('add-import.no-grab', { fitting: fits.slice(0, 10), fittingCount: fits.length, indexerErrors: asked.indexer_errors ?? asked.error, request: now, job })
    side = fits.length ? 'product' : 'release/indexer'
  }
  if (grab?.state !== 'imported') throw new Error(`the grab did not import: ${grab ? `${grab.state} ${grab.message ?? ''} (${grab.release_title})` : 'no grab was made'}`)
  const onDisk = readdirSync(join(state.root, 'movies'), { recursive: true }).filter((f) => /\.\w+$/.test(String(f)))
  saveJson('add-import.library-folder', onDisk)
  if (onDisk.length) throw new Error(`an on-demand import wrote files to the library folder: ${onDisk.join(', ')}`)

  step('watch-start: the viewer opens the film from search and presses Play; the picture moves')
  const playback = page.waitForResponse((r) => /\/api\/v1\/items\/[^/]+\/playback$/.test(r.url()) && r.request().method() === 'POST', { timeout: 120_000 })
  side = 'product'
  await page.goto(app(`/search?q=${encodeURIComponent(QUERY)}`))
  // A search hit opens the details dialog; its Open link goes to the title page. Online results load first: scope
  // the click to "In your library".
  await page.getByRole('region', { name: 'In Your Library', exact: true }).getByRole('button', { name: new RegExp(`^${MOVIE}(?![:\\w])`) }).first().click()
  await page.getByRole('dialog').getByRole('link', { name: 'Open', exact: true }).click()
  await expect(page).toHaveURL(/#\/title\/[^/?]+/)
  await evidence(page, 'watch-title')
  await page.getByRole('button', { name: /^(Play|Resume|Continue)/ }).first().click()
  await expect(page).toHaveURL(/#\/watch\/[^/?]+/)
  const answer = await playback
  saveJson('watch-start.playback', { status: answer.status(), body: await answer.json().catch(() => null) })
  if (!answer.ok()) throw new Error(`playback start: ${answer.status()}`)

  const player = page.getByLabel('Player', { exact: true })
  const video = player.locator('video')
  const failure = page.getByText("Can't play this")
  /** Waits until the video plays past `from` + 2 s; a player error fails with its technical details. */
  const playsFrom = async (from, label) => {
    const end = Date.now() + 90_000
    for (;;) {
      if (await failure.isVisible()) {
        const details = page.getByText('Technical Details')
        if (await details.isVisible()) await details.click()
        await evidence(page, `${label}-error`)
        throw new Error(`the player shows "Can't play this": ${(await page.locator('body').innerText()).replace(/\s+/g, ' ').slice(0, 600)}`)
      }
      const t = await video.evaluate((v) => v.currentTime).catch(() => 0)
      if (t >= from + 2) return t
      if (Date.now() > end) throw new Error(`the video did not play past ${from + 2} s in 90 s (at ${t} s)`)
      await sleep(500)
    }
  }
  await expect(player).toBeVisible()
  const started = await playsFrom(0, 'watch-start')
  const facts = await video.evaluate((v) => ({ currentTime: v.currentTime, duration: v.duration, width: v.videoWidth, height: v.videoHeight, error: v.error?.code ?? null }))
  saveJson('watch-start.video', facts)
  await evidence(page, 'watch-start')
  if (facts.height < 2000) step(`note: the picture is ${facts.width}x${facts.height}, not 4K (the server converted it)`)

  step('watch-seek: seek to the middle with the Seek slider; it plays on from there')
  const box = await video.boundingBox()
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await expect(player).toHaveAttribute('data-up', /.*/)
  const slider = player.getByRole('slider', { name: 'Seek' })
  const bar = await slider.boundingBox()
  await page.mouse.click(bar.x + bar.width / 2, bar.y + bar.height / 2)
  const middle = facts.duration / 2
  await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 30_000 }).toBeGreaterThan(middle * 0.9)
  const seeked = await playsFrom(await video.evaluate((v) => v.currentTime), 'watch-seek')
  saveJson('watch-seek.video', { started, seeked, duration: facts.duration })
  await evidence(page, 'watch-seek')
  if (!film.year) return
  recordOutcome(FEATURE, film.title, { outcome: 'pass', release: grab.release_title })
  } catch (e) {
    step(`TRIAGE ${side}: ${String(e.message ?? e).slice(0, 300)}`)
    saveJson('triage', { film: film.title, side, error: String(e.message ?? e) })
    if (film.year) recordOutcome(FEATURE, film.title, { outcome: 'fail', triage: side, error: String(e.message ?? e).slice(0, 300) })
    throw e
  }
}
