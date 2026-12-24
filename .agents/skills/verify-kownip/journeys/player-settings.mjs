// Feature map: features/player-settings.md. The Player page's Video and Audio settings: the removed rows are gone, every
// remaining Video row and Remember volume works and saves to the `playback` preference, and the player follows them.
// Run: node <skill>/bin/verify-kownip.mjs drive player-settings [--phone]
const MOVIE = 'The Biggest Little Farm: The Return'
const QUERY = 'biggest little'
const PLAYBACK = '/api/v1/me/preferences/playback'

export default async function playerSettings(args) {
  const viewer = await args.api('viewer')
  // Always clear: a stored Never or a preset would change what the other journeys see.
  try {
    await journey({ ...args, viewer })
    await episodes({ ...args, viewer })
  } finally { await viewer.del(PLAYBACK).catch(() => {}) }
}

async function journey({ page, app, expect, step, evidence, saveJson, viewer, phone }) {
  const putOf = (r) => r.url().includes(PLAYBACK) && r.request().method() === 'PUT'
  /** Clicks `target` and returns the saved document. */
  const save = async (label, target) => {
    const [res] = await Promise.all([page.waitForResponse(putOf), target.click({ force: true })])
    if (!res.ok()) throw new Error(`PUT playback failed: ${res.status()}`)
    const body = await res.json()
    saveJson(label, body)
    return body.value
  }

  step('ps-reset: start from an empty playback preference')
  await viewer.del(PLAYBACK).catch(() => {})

  step('ps-removed: Picture fit, Resume where you left off, Button style and Control size are gone')
  await page.goto(app('/preferences/player?tab=video'))
  await expect(page.getByRole('radiogroup', { name: 'Preferred quality' })).toBeVisible()
  for (const gone of ['Picture fit', 'Resume where you left off', 'Button style', 'Control size']) {
    await expect(page.getByText(gone, { exact: true })).toHaveCount(0)
  }
  await page.waitForLoadState('networkidle')
  await page.waitForTimeout(500)
  await evidence(page, 'ps-video-tab', { fullPage: true })

  step('ps-quality: Preferred quality 720p saves')
  const quality = page.getByRole('radiogroup', { name: 'Preferred quality' })
  await expect(quality.getByRole('radio', { name: 'Original' })).toBeEnabled()
  await expect(quality.getByRole('radio', { name: 'Automatic' })).toBeChecked()
  let doc = await save('ps-quality.playback', quality.getByRole('radio', { name: '720p' }))
  if (doc.quality !== '720p') throw new Error(`quality not saved: ${JSON.stringify(doc)}`)
  await expect(quality.getByRole('radio', { name: '720p' })).toBeChecked()

  step('ps-hide: Hide controls after Never saves')
  const hide = page.getByRole('radiogroup', { name: 'Hide controls after' })
  await expect(hide.getByRole('radio', { name: '3 s' })).toBeChecked()
  await expect(hide.getByRole('radio', { name: 'Never' })).toBeEnabled()
  doc = await save('ps-hide.playback', hide.getByRole('radio', { name: 'Never' }))
  if (doc.hide_controls_seconds !== 0 || doc.quality !== '720p') throw new Error(`hide not saved: ${JSON.stringify(doc)}`)

  step('ps-switches: Play next episode and Skip intro button save and keep the other fields')
  for (const [name, field] of [['Play next episode', 'autoplay_next_episode'], ['Skip intro button', 'skip_buttons']]) {
    const sw = page.getByRole('switch', { name })
    await expect(sw).toBeEnabled()
    await expect(sw).toBeChecked()
    doc = await save(`ps-${field}.playback`, sw)
    if (doc[field] !== false) throw new Error(`${field} not saved: ${JSON.stringify(doc)}`)
    doc = await save(`ps-${field}-on.playback`, sw)
    if (doc[field] !== true) throw new Error(`${field} not turned back on: ${JSON.stringify(doc)}`)
  }
  await expect(page.getByText('Coming soon').first()).toBeVisible() // Seek thumbnails stays planned
  await expect(page.locator('[data-setting="quality"]').getByText('Coming soon')).toHaveCount(0)
  await evidence(page, 'ps-video-saved', { fullPage: true })

  step('ps-reload: the choices are still there after a reload')
  await page.reload()
  await expect(page.getByRole('radiogroup', { name: 'Preferred quality' }).getByRole('radio', { name: '720p' })).toBeChecked()
  await expect(page.getByRole('radiogroup', { name: 'Hide controls after' }).getByRole('radio', { name: 'Never' })).toBeChecked()

  step('ps-volume-row: Remember volume on the Audio tab is on and works')
  await page.goto(app('/preferences/player?tab=audio'))
  const remember = page.getByRole('switch', { name: 'Remember volume' })
  await expect(remember).toBeEnabled()
  await expect(remember).toBeChecked()
  await page.waitForLoadState('networkidle')
  await page.waitForTimeout(500)
  await evidence(page, 'ps-audio-tab', { fullPage: true })

  step('ps-play: the movie starts at 720p and the controls stay up (Never)')
  await page.goto(app(`/search?q=${encodeURIComponent(QUERY)}`))
  await page.getByRole('region', { name: 'In your library', exact: true }).getByRole('button', { name: new RegExp(`^${MOVIE}`) }).first().click()
  // A search hit opens its details dialog; the Open link goes to the title page (since 8340a2bc).
  // On a phone the dialog is a bottom sheet, and only a tap opens the link (features/title-actions.md, Gotchas).
  const openLink = page.getByRole('dialog').getByRole('link', { name: 'Open', exact: true })
  await (phone ? openLink.tap() : openLink.click())
  await expect(page).toHaveURL(/#\/title\/[^/?]+/)
  const playReq = page.waitForRequest((r) => /\/api\/v1\/items\/[^/]+\/playback$/.test(r.url()) && r.method() === 'POST')
  await page.getByRole('button', { name: /^(Play|Resume|Continue)/ }).first().click()
  const body = (await playReq).postDataJSON()
  saveJson('ps-play.request', body)
  if (body.quality !== '720p') throw new Error(`first stream did not ask for 720p: ${JSON.stringify(body)}`)
  const player = page.getByLabel('Player', { exact: true })
  await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 60_000 })
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 15_000 })
  await page.waitForTimeout(6_000) // longer than every delay on offer
  await expect(player).toHaveAttribute('data-up', /.*/)
  await evidence(page, 'ps-play-controls-up')

  // A phone has no volume slider: its buttons set the volume.
  if (phone) return
  step('ps-volume: a volume set in the player is used by the next stream')
  const slider = player.getByRole('slider', { name: 'Volume' })
  // The slider shows on hover; the keyboard sets it as a person would (Home is 0, each arrow 0.01).
  await slider.focus()
  await page.keyboard.press('Home')
  for (let i = 0; i < 35; i++) await page.keyboard.press('ArrowRight')
  await expect.poll(() => player.locator('video').evaluate((v) => v.volume)).toBeCloseTo(0.35, 2)
  await page.reload()
  await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 60_000 })
  await expect.poll(() => player.locator('video').evaluate((v) => v.volume)).toBeCloseTo(0.35, 2)
  await evidence(page, 'ps-volume-kept')
  await player.getByRole('button', { name: 'Back', exact: true }).click() // ends the stream: a later Play would swap a corner stream
  await expect(player).toHaveCount(0)
}

/** The two settings that need an episode: Skip intro button and Play next episode. Abbott Elementary S1 E1 and E2 are
    64-second clips in the copy of the data; the admin marks 0-20 s of E1 as its intro by hand (a manual segment). */
async function episodes({ page, app, expect, step, evidence, saveJson, api, viewer, phone }) {
  const SERIES = 'Abbott Elementary'
  step('ps-ep-setup: find Abbott Elementary S1 E1 and E2; the admin marks 0-20 s of E1 as its intro')
  const { items: hits } = await viewer.get(`/api/v1/search?q=${encodeURIComponent(SERIES)}&kind=series`)
  const series = hits.find((h) => h.kind === 'series' && h.title === SERIES)
  if (!series) throw new Error(`precondition: no series ${SERIES} in the data (features/player-settings.md, Gotchas)`)
  const { items } = await viewer.get(`/api/v1/series/${series.id}/episodes`)
  const ep = (n) => items.find((e) => e.season_number === 1 && e.number === n && e.files?.length)
  const [first, second] = [ep(1), ep(2)]
  if (!first || !second) throw new Error('precondition: S1 E1 and S1 E2 need a file each')
  const admin = await api('admin')
  saveJson('ps-ep-intro', await admin.put(`/api/v1/admin/segments/files/${first.files[0].id}/intro`, { spans: [{ start_ms: 0, end_ms: 20_000 }] }))
  // The data has no detected segments; the hand-made one is removed at the end, so later runs start the same.
  try {
    await episodeChecks({ page, app, expect, step, evidence, viewer, phone, series, first, second })
  } finally {
    await admin.del(`/api/v1/admin/segments/files/${first.files[0].id}/intro`).catch(() => {})
  }
}

async function episodeChecks({ page, app, expect, step, evidence, viewer, phone, series, first, second }) {
  // The Preferences side menu has a link named "Player" too; the player itself is the one with `data-mode`.
  const player = page.getByLabel('Player', { exact: true }).and(page.locator('[data-mode]'))
  const video = player.locator('video')
  const setSwitch = async (name, on) => {
    await closePlayer() // the corner player would sit over the switches
    await page.goto(app('/preferences/player?tab=video'))
    const sw = page.getByRole('switch', { name })
    await expect(sw).toBeEnabled()
    if ((await sw.isChecked()) !== on) {
      await Promise.all([page.waitForResponse((r) => r.url().includes(PLAYBACK) && r.request().method() === 'PUT'), sw.click()])
    }
    await expect(sw).toBeChecked({ checked: on })
  }
  /** Ends a stream that is still open, on the player page (Back) or in the corner (Close). A Play on another title
      would otherwise swap the corner's stream and stay on the page (features/player-settings.md, Gotchas). */
  const closePlayer = async () => {
    if (!(await player.count())) return
    if ((await player.getAttribute('data-mode')) === 'full') {
      await player.getByRole('button', { name: 'Back', exact: true }).click({ force: true })
    } else {
      await player.hover()
      const close = player.getByRole('button', { name: 'Close', exact: true })
      await expect(close).toBeVisible()
      await close.click()
    }
    await expect(player).toHaveCount(0)
  }
  /** From the series page, as a viewer would. Clears the saved position first, so each play starts at 0. */
  const playFirst = async () => {
    await closePlayer()
    await page.waitForLoadState('networkidle') // closing saves the position: delete it after that save
    await viewer.del(`/api/v1/items/${first.id}/progress`).catch(() => {})
    await page.goto(app(`/title/${series.id}`))
    await page.reload() // the page keeps the progress it read before
    const list = page.getByRole('region', { name: 'Episodes' })
    if (phone) {
      // At phone width a row opens the episode's sheet, which holds Play.
      await list.getByRole('button', { name: new RegExp(`^E${first.number} ${first.title}`) }).click()
      await page.getByRole('dialog', { name: `S${first.season_number} · E${first.number}` }).getByRole('button', { name: 'Play', exact: true }).click()
    } else {
      await list.getByRole('button', { name: `Play ${first.title}` }).click()
    }
    await expect(page).toHaveURL(new RegExp(`#/watch/${first.id}`))
    await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 60_000 })
    await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 15_000 })
  }
  /** Seeks to 4 s before the end with the seek bar, as a viewer drags it. */
  const nearEnd = async () => {
    if ((await player.getAttribute('data-up')) === null) {
      const b = await video.boundingBox()
      if (phone) await page.touchscreen.tap(b.x + b.width / 2, b.y + b.height / 2)
      else await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2)
    }
    const bar = await player.getByRole('slider', { name: 'Seek' }).boundingBox()
    const duration = await video.evaluate((v) => v.duration)
    const x = bar.x + bar.width * ((duration - 4) / duration)
    await page.mouse.click(x, bar.y + bar.height / 2)
    await expect.poll(() => video.evaluate((v) => v.duration - v.currentTime), { timeout: 10_000 }).toBeLessThan(8)
  }

  step('ps-skip-on (control): with Skip intro button on, the intro offers "Skip intro"')
  await setSwitch('Skip intro button', true)
  await playFirst()
  await expect(player.getByRole('button', { name: 'Skip intro' })).toBeVisible({ timeout: 10_000 })
  await evidence(page, 'ps-skip-on')

  step('ps-skip-off: with Skip intro button off, the same intro offers no skip button')
  await setSwitch('Skip intro button', false)
  await playFirst()
  await page.waitForTimeout(3_000)
  const at = await video.evaluate((v) => v.currentTime)
  if (at >= 20) throw new Error(`left the intro before the check (${at} s)`)
  await expect(player.getByRole('button', { name: 'Skip intro' })).toHaveCount(0)
  await evidence(page, 'ps-skip-off')
  await setSwitch('Skip intro button', true)

  step('ps-next-off: with Play next episode off, the end offers the next episode with no countdown and waits')
  await setSwitch('Play next episode', false)
  await playFirst()
  await nearEnd()
  const prompt = page.getByRole('alertdialog', { name: 'Up next' })
  await expect(prompt).toBeVisible({ timeout: 15_000 })
  await expect(prompt).not.toContainText(/\d+ s/)
  await evidence(page, 'ps-next-off.prompt')
  await page.waitForTimeout(13_000) // longer than the 10 s countdown
  await expect(page).toHaveURL(new RegExp(`#/watch/${first.id}`))
  await expect(prompt).toBeVisible()
  await prompt.getByRole('button', { name: 'Play now' }).click()
  await expect(page).toHaveURL(new RegExp(`#/watch/${second.id}`))
  await evidence(page, 'ps-next-off.played')

  step('ps-next-on (control): with Play next episode on, the countdown starts the next episode by itself')
  await setSwitch('Play next episode', true)
  await playFirst()
  await nearEnd()
  await expect(prompt).toBeVisible({ timeout: 15_000 })
  await expect(prompt).toContainText(/\d+ s/)
  await evidence(page, 'ps-next-on.countdown')
  await expect(page).toHaveURL(new RegExp(`#/watch/${second.id}`), { timeout: 20_000 })
}
