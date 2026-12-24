// Feature map: features/player-glass.md. The liquid glass of the player's buttons: it shows the film, it draws only while the buttons
// show, it follows its settings, and the plain buttons come back where it cannot run.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive player-glass (and --phone)
const FILM = 'Track Test' // 20 seconds of a moving test picture
const KEY = 'kow.player.glass'

export default async function playerGlass({ open, app, expect, step, evidence, saveJson, api, phone }) {
  const admin = await api('admin')
  const films = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const film = films && (await admin.get(`/api/v1/libraries/${films.id}/titles`)).items.find((t) => t.title === FILM)
  if (!film) throw new Error(`precondition: no movie ${FILM}; use launch --fresh`)

  /** A player page. `prepare` runs in the page before the app, to take something away from the browser. */
  const player = async (prepare) => {
    const page = await open('viewer', phone ? { phone: true } : { viewport: { width: 1400, height: 788 } })
    // Only counts: what the glass draws and reads. It changes nothing.
    await page.addInitScript(() => {
      window.__glass = { draws: 0, frames: 0 }
      const { drawArraysInstanced } = WebGL2RenderingContext.prototype, { drawImage } = CanvasRenderingContext2D.prototype
      WebGL2RenderingContext.prototype.drawArraysInstanced = function (...a) { window.__glass.draws++; window.__glass.context = this; return drawArraysInstanced.apply(this, a) }
      CanvasRenderingContext2D.prototype.drawImage = function (...a) { if (a[0] instanceof HTMLVideoElement) window.__glass.frames++; return drawImage.apply(this, a) }
    })
    if (prepare) await page.addInitScript(prepare)
    await page.goto(app(`/title/${film.id}`))
    await page.getByRole(phone ? 'dialog' : 'region', { name: FILM, exact: true }).getByRole('button', { name: /^(Play|Resume)\b/ }).first().click()
    const pl = page.locator('.pl[aria-label="Player"]')
    await expect(pl).not.toHaveAttribute('data-boot', /.*/, { timeout: 60_000 })
    await expect(pl).not.toHaveAttribute('data-opening', /.*/, { timeout: 30_000 })
    const video = pl.locator('video')
    const wake = async () => {
      const b = await pl.boundingBox()
      if (!phone) await page.mouse.move(b.x + 80 + Math.random() * 40, b.y + b.height / 2)
      else if (!(await pl.getAttribute('data-up'))) await page.touchscreen.tap(b.x + b.width / 2, b.y + b.height * 0.3)
      await expect(pl).toHaveAttribute('data-up', /.*/)
    }
    const counts = () => page.evaluate(() => ({ draws: window.__glass.draws, frames: window.__glass.frames, film: document.querySelector('video').getVideoPlaybackQuality().totalVideoFrames }))
    /** What is drawn and read in a second. */
    const second = async () => { const a = await counts(); await page.waitForTimeout(1000); const b = await counts(); return { draws: b.draws - a.draws, frames: b.frames - a.frames, film: b.film - a.film } }
    const from = (t) => video.evaluate((v, t) => { v.currentTime = t }, t)
    const canvas = pl.locator('.pl-glass > canvas')
    return { page, pl, video, wake, second, from, canvas }
  }
  const glazed = (pl) => expect(pl, 'the glass is drawn').toHaveAttribute('data-glass', '', { timeout: 15_000 })
  const plain = async (pl) => {
    await expect(pl, 'the plain buttons are back').not.toHaveAttribute('data-glass', /.*/, { timeout: 15_000 })
    // The button's own paint: its material fill is there again.
    expect(await pl.locator('.pl-btn').first().evaluate((b) => getComputedStyle(b).backdropFilter)).toMatch(/blur/)
  }

  step('pg-draw: the glass draws one time for each film frame, and one canvas serves all buttons')
  const a = await player()
  await a.from(1)
  await a.wake()
  await glazed(a.pl)
  await expect(a.canvas).toHaveCount(1)
  const shown = await a.second()
  expect(shown.frames, 'one read for each film frame').toBeLessThanOrEqual(shown.film + 2)
  expect(shown.frames).toBeGreaterThan(10)
  await evidence(a.page, 'pg-draw')

  step('pg-rest: nothing is drawn or read when the controls are hidden')
  await a.from(1)
  await expect(a.pl).not.toHaveAttribute('data-up', /.*/, { timeout: 15_000 })
  await expect(a.canvas).toBeHidden()
  const hidden = await a.second()
  expect(hidden).toMatchObject({ draws: 0, frames: 0 })
  expect(hidden.film, 'the film plays on').toBeGreaterThan(10)

  step('pg-pause: nothing is drawn while a paused film stands still, also with the controls up')
  await a.video.evaluate((v) => v.pause())
  await a.wake()
  await a.page.waitForTimeout(700)
  await glazed(a.pl)
  const paused = await a.second()
  expect(paused).toMatchObject({ draws: 0, frames: 0 })
  saveJson('pg-counts', { shown, hidden, paused })

  step('pg-settings: a change in another tab shows at once, and off gives the plain buttons')
  const other = await a.page.context().newPage()
  await other.goto(app('/preferences/player'))
  const standard = await other.getByRole('slider', { name: 'Transparency' }).inputValue() // nothing was changed yet: the default
  await other.getByRole('switch', { name: 'Liquid glass' }).click({ force: true })
  await plain(a.pl)
  await other.getByRole('switch', { name: 'Liquid glass' }).click({ force: true })
  await a.page.bringToFront()
  await a.wake()
  await glazed(a.pl)
  await other.getByRole('radiogroup', { name: 'Glass preset' }).getByRole('radio', { name: 'Clear' }).click({ force: true })
  await expect.poll(() => a.page.evaluate((k) => JSON.parse(localStorage.getItem(k)).transparency, KEY)).toBe(100)
  await other.getByRole('button', { name: 'Reset to default' }).click()
  await expect.poll(() => a.page.evaluate((k) => JSON.parse(localStorage.getItem(k)).transparency, KEY)).toBe(Number(standard))
  await other.close()

  step('pg-solid: Reduce transparency gives solid buttons')
  const look = (v) => a.page.evaluate((v) => { localStorage.setItem('kow-look', v); window.dispatchEvent(new StorageEvent('storage', { key: 'kow-look', newValue: v, storageArea: localStorage })) }, v)
  await look(JSON.stringify({ reduceTransparency: 'on' }))
  await expect(a.pl).not.toHaveAttribute('data-glass', /.*/)
  await expect(a.canvas).toHaveCount(0)
  await look('{}')
  await a.wake()
  await glazed(a.pl)

  step('pg-corner: the corner card has the glass while its controls show, and also over a dialog')
  await a.pl.getByRole('button', { name: 'Minimise to a small window' }).click()
  await expect(a.pl).toHaveAttribute('data-mode', 'mini')
  if (!phone) {
    await a.pl.hover()
    await expect(a.canvas).toBeVisible()
    await evidence(a.page, 'pg-corner')
    await a.page.getByRole('button', { name: 'More actions' }).first().click()
    await a.page.getByRole('menuitem', { name: 'Get Info' }).click()
    const card = a.page.getByRole('group', { name: 'Mini player' })
    await card.hover()
    await expect(card).toHaveAttribute('data-glass', '')
    await expect(a.canvas).toBeVisible()
    await a.page.waitForTimeout(500)
    await evidence(a.page, 'pg-dialog')
    await a.page.keyboard.press('Escape')
    await a.page.mouse.move(300, 300)
    await expect(a.canvas, 'no controls, no canvas').toBeHidden()
  } else await evidence(a.page, 'pg-corner')

  step('pg-lost: a lost WebGL context gives the plain buttons, and the glass comes back with it')
  const lost = await player()
  await lost.video.evaluate((v) => v.pause())
  await lost.wake()
  await glazed(lost.pl)
  await lost.page.evaluate(() => { window.__lose = window.__glass.context.getExtension('WEBGL_lose_context'); window.__lose.loseContext() })
  await plain(lost.pl)
  await lost.page.evaluate(() => window.__lose.restoreContext())
  await lost.wake()
  await glazed(lost.pl)

  step('pg-refused: a film that the page may not read keeps the plain buttons')
  const refused = await player(() => {
    const { drawImage } = CanvasRenderingContext2D.prototype
    CanvasRenderingContext2D.prototype.drawImage = function (...a) { if (a[0] instanceof HTMLVideoElement) throw new DOMException('tainted', 'SecurityError'); return drawImage.apply(this, a) }
  })
  await refused.wake()
  await refused.page.waitForTimeout(500)
  await plain(refused.pl)

  step('pg-none: without WebGL the plain buttons stay, and the setting says so')
  const none = await player(() => {
    const { getContext } = HTMLCanvasElement.prototype
    HTMLCanvasElement.prototype.getContext = function (kind, ...a) { return kind === 'webgl2' ? null : getContext.call(this, kind, ...a) }
  })
  await none.wake()
  await plain(none.pl)
  await none.page.goto(app('/preferences/player'))
  await expect(none.page.getByText('This browser cannot draw liquid glass, so the player shows its plain buttons.')).toBeVisible()
  await expect(none.page.getByRole('switch', { name: 'Liquid glass' })).toBeDisabled()
  await evidence(none.page, 'pg-none')

  step('pg-slow: a GPU that needs 20 ms for each drawing gives the plain buttons for this visit')
  const slow = await player(() => {
    const { getQueryParameter } = WebGL2RenderingContext.prototype
    WebGL2RenderingContext.prototype.getQueryParameter = function (query, name) { return name === this.QUERY_RESULT ? 20e6 : getQueryParameter.call(this, query, name) }
  })
  if (await slow.page.evaluate(() => !!document.createElement('canvas').getContext('webgl2').getExtension('EXT_disjoint_timer_query_webgl2'))) {
    await slow.from(1)
    await slow.wake()
    await expect(slow.canvas).toHaveCount(0, { timeout: 10_000 })
    await plain(slow.pl)
  } else step('pg-slow: not verified, this browser does not time the GPU')

  step('pg-prefs: the preview has the glass, and the page fits its window')
  const prefs = await open('viewer', phone ? { phone: true } : { viewport: { width: 1400, height: 1000 } })
  await prefs.goto(app('/preferences/player'))
  await prefs.locator('.pf-glass').scrollIntoViewIfNeeded()
  await expect(prefs.locator('.pf-glass')).toHaveAttribute('data-glass', '', { timeout: 15_000 })
  await expect(prefs.locator('.pf-stage-art[data-playing] .pf-glass')).toHaveCount(0, { timeout: 15_000 })
  expect(await prefs.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0)
  await evidence(prefs, 'pg-prefs')
}
