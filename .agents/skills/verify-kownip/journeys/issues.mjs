// Feature map: features/issues.md. A viewer reports a problem with a film, a series and an episode, and a playback
// error from the player; the admin finds each one on #/admin/issues with its report, and opens the title from it.
// Run: node <skill>/bin/verify-kownip.mjs launch --fresh, then drive issues
import { copyFileSync, readFileSync, statSync, utimesSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const MOVIE = 'Test Movie'
const SERIES = 'Test Show'
const MOVIE_FILE = 'films/Test Movie (2020)/Test Movie (2020).mp4'

export default async function issues({ page, open, app, expect, step, evidence, saveJson, api, state, phone }) {
  if (!state.fresh) throw new Error('this journey breaks a media file and needs a fresh install: `stop`, then `launch --fresh`')
  const admin = await api()
  const titleId = async (library, name) => {
    const lib = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === library)
    const title = (await admin.get(`/api/v1/libraries/${lib.id}/titles`)).items.find((t) => t.title === name)
    if (!title) throw new Error(`no title ${name} in ${library}`)
    return title.id
  }
  const movieId = await titleId('Films', MOVIE)
  const seriesId = await titleId('Shows', SERIES)
  const sent = []
  try {
    await journey()
  } finally {
    step('iss-cleanup: the admin deletes the issues this journey made')
    for (const id of sent) await admin.del(`/api/v1/admin/issues/${id}`).catch(() => {})
  }

  async function journey() {

  /** Opens Report a problem from `trigger`'s menu, picks `problem`, writes `note`, sends, and returns moss's answer. */
  const report = async (label, openMenu, problem, note) => {
    await openMenu()
    await page.getByRole('menuitem', { name: 'Report a problem', exact: true }).click()
    const dialog = page.getByRole('alertdialog', { name: 'Report a problem' })
    await expect(dialog).toBeVisible()
    await expect(dialog.getByRole('button', { name: 'Send' })).toBeDisabled() // nothing picked yet
    await dialog.getByRole('radio', { name: problem }).click()
    await dialog.getByRole('textbox', { name: /Note/ }).fill(note)
    await evidence(page, `${label}.dialog`)
    const [res] = await Promise.all([
      page.waitForResponse((r) => r.url().endsWith('/api/v1/issues') && r.request().method() === 'POST'),
      dialog.getByRole('button', { name: 'Send' }).click(),
    ])
    expect(res.status(), 'POST /api/v1/issues').toBe(201)
    const body = { request: res.request().postDataJSON(), answer: await res.json() }
    saveJson(`${label}.sent`, body)
    await expect(page.getByText('Sent to the admin.')).toBeVisible()
    await expect(dialog).toHaveCount(0)
    sent.push(body.answer.id)
    return body
  }
  const titleMore = () => page.getByRole('button', { name: phone ? 'More' : 'More actions' }).first().click()

  step('iss-movie: a viewer reports wrong subtitles on a film from its More menu')
  await page.goto(app(`/title/${movieId}`))
  await expect(page.getByRole('heading', { name: MOVIE }).first()).toBeVisible()
  let body = await report('iss-movie', titleMore, /The subtitles are wrong or missing/, 'The English subtitles are in Spanish.')
  expect(body.request).toMatchObject({ item_id: movieId, client: { message: 'The subtitles are wrong or missing' } })
  expect(body.request.request_id).toBeUndefined()

  step('iss-series: a viewer reports missing episodes on a series')
  await page.goto(app(`/title/${seriesId}`))
  await expect(page.getByRole('heading', { name: SERIES }).first()).toBeVisible()
  body = await report('iss-series', titleMore, /Episodes are missing/, 'Season 2 is not here.')
  expect(body.request).toMatchObject({ item_id: seriesId, client: { message: 'Episodes are missing' } })

  if (!phone) {
    step('iss-episode: a viewer reports a bad picture on an episode from its row menu')
    const kebab = page.getByRole('button', { name: /^Actions for / }).first()
    await expect(kebab).toBeVisible()
    body = await report('iss-episode', () => kebab.click(), /The picture or sound is bad/, 'The picture stutters at the start.')
    expect(body.request.item_id).not.toBe(seriesId)
    expect(body.request.client.message).toBe('The picture or sound is bad')
  }

  step('iss-player: a film whose file is broken fails in the player, and Report problem sends it')
  // Verification scaffolding: the file is replaced with noise of the same size and time, so moss still serves it as
  // the file it scanned and the browser fails on it. The original is put back at the end.
  const file = join(state.root, MOVIE_FILE)
  const keep = join(state.root, 'issues-original.mp4') // in the run's temp folder: `stop` deletes it
  const { size, atime, mtime } = statSync(file)
  copyFileSync(file, keep)
  try {
    const noise = Buffer.alloc(size)
    for (let i = 0; i < size; i++) noise[i] = (i * 2654435761) >>> 24
    writeFileSync(file, noise)
    utimesSync(file, atime, mtime)
    await page.goto(app(`/watch/${movieId}?title=${encodeURIComponent(MOVIE)}`))
    await expect(page.getByRole('heading', { name: "Can't play this" })).toBeVisible({ timeout: 60_000 })
    await evidence(page, 'iss-player.failed')
    const toggle = page.getByRole('button', { name: 'Technical details' })
    await expect(toggle).toHaveAttribute('aria-expanded', 'false')
    await toggle.click()
    await expect(toggle).toHaveAttribute('aria-expanded', 'true')
    await expect(page.locator('.pl-error-details')).toContainText('HLS.js') // the panel has no role of its own
    await page.waitForTimeout(300) // the chevron turns (--dur-base) before the shot
    await evidence(page, 'iss-player.details')
    await page.getByRole('button', { name: 'Report problem' }).click()
    const details = page.getByRole('alertdialog', { name: "Can't play this" })
    await expect(details).toBeVisible()
    await details.getByRole('button', { name: 'View report' }).click()
    const reportView = page.getByRole('alertdialog', { name: 'Error report' })
    await expect(reportView.locator('pre')).toContainText(`item: ${movieId}`)
    await expect(reportView.locator('pre')).toContainText('## What kownip knows')
    await evidence(page, 'iss-player.report')
    await reportView.getByRole('button', { name: 'Back' }).click()
    await details.getByRole('button', { name: 'Send to admin' }).click()
    const send = page.getByRole('alertdialog', { name: 'Send to admin' })
    await send.getByRole('textbox', { name: /Note/ }).fill('It fails at once.')
    const [res] = await Promise.all([
      page.waitForResponse((r) => r.url().endsWith('/api/v1/issues') && r.request().method() === 'POST'),
      send.getByRole('button', { name: 'Send' }).click(),
    ])
    expect(res.status(), 'POST /api/v1/issues').toBe(201)
    body = { request: res.request().postDataJSON(), answer: await res.json() }
    saveJson('iss-player.sent', body)
    expect(body.request.item_id).toBe(movieId)
    expect(body.request.client.details).toContain('stream path:')
    sent.push(body.answer.id)
  } finally {
    writeFileSync(file, readFileSync(keep))
    utimesSync(file, atime, mtime)
  }

  step('iss-admin: the admin sees every report on Issues, reads one, and opens its title')
  const desk = await open('admin', { phone })
  await desk.goto(app('/admin/issues'))
  const table = desk.getByRole('grid', { name: 'Issues' }).or(desk.getByRole('table', { name: 'Issues' }))
  await expect(table).toBeVisible()
  const list = await admin.get('/api/v1/admin/issues?status=open')
  saveJson('iss-admin.list', list)
  for (const id of sent) expect(list.items.map((i) => i.id)).toContain(id)
  const movieIssue = list.items.find((i) => i.id === sent[0])
  expect(movieIssue).toMatchObject({ item_id: movieId, code: 'client_error', title: `${MOVIE} (2020): The subtitles are wrong or missing` })
  await expect(desk.getByText(movieIssue.title)).toBeVisible()
  await evidence(desk, 'iss-admin.list')
  await desk.getByText(movieIssue.title).click()
  const modal = desk.getByRole('dialog', { name: phone ? 'Issue' : movieIssue.title, exact: true })
  await expect(modal.getByRole('heading', { name: movieIssue.title })).toBeVisible()
  const part = modal.getByRole('tabpanel')
  await expect(part).toContainText('The English subtitles are in Spanish.')
  await evidence(desk, 'iss-admin.modal')
  await expect(modal.getByRole('tab', { name: 'Summary' })).toHaveCount(0) // no request and no job: nothing to sum up
  await modal.getByRole('tab', { name: 'Title', exact: true }).click()
  await expect(part).toContainText(MOVIE_FILE.split('/').slice(1).join('/'))
  await modal.getByRole('tab', { name: 'End of moss.log' }).click()
  await desk.waitForTimeout(600) // the line slides to the tab before the shot
  await evidence(desk, 'iss-admin.log')
  const stored = await admin.get(`/api/v1/admin/issues/${movieIssue.id}`)
  saveJson('iss-admin.issue', stored)
  expect(stored.report).not.toMatch(/failed request: [^\n]* 404 /) // a 404 the app expects is not a failure
  await modal.getByRole('link', { name: 'Open Title' }).click()
  await expect(desk).toHaveURL(new RegExp(`#/title/${movieId}$`))
  await expect(desk.getByRole('heading', { name: MOVIE }).first()).toBeVisible()
  await evidence(desk, 'iss-admin.title')
  }
}
