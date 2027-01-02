// Feature map: features/player-glass.md. The liquid glass of the player's buttons: it shows the film, it draws only while the buttons
// show, it follows its settings, and the plain buttons come back where it cannot run.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive player-glass (and --phone)
import { spawnSync } from 'node:child_process'
import { mkdirSync, rmSync } from 'node:fs'
import { dirname, join } from 'node:path'

const FILM = 'Track Test' // 20 seconds of a moving test picture
const LONG = 'Slow Link' // 150 seconds at about 8 Mbit/s: too much to load ahead, and too much for a slow network
const LATE = 42 // the frames that a 4K film lost in each stop at 2.5 Mbit/s, with the glass and without
const KEY = 'kow.player.glass'

export default async function playerGlass({ open, app, expect, step, evidence, saveJson, api, state, phone }) {
  const admin = await api('admin')
  const films = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const film = films && (await admin.get(`/api/v1/libraries/${films.id}/titles`)).items.find((t) => t.title === FILM)
  if (!film) throw new Error(`precondition: no movie ${FILM}; use launch --fresh`)

  /** A player page. `prepare` runs in the page before the app, to take something away from the browser. */
  const player = async (prepare, title = film) => {
    const page = await open('viewer', phone ? { phone: true } : { viewport: { width: 1400, height: 788 } })
    // Only counts: what the glass draws and reads. It changes nothing.
    await page.addInitScript(() => {
      window.__glass = { draws: 0, frames: 0 }
      const { drawArraysInstanced } = WebGL2RenderingContext.prototype, { drawImage } = CanvasRenderingContext2D.prototype
      WebGL2RenderingContext.prototype.drawArraysInstanced = function (...a) { window.__glass.draws++; window.__glass.context = this; return drawArraysInstanced.apply(this, a) }
      CanvasRenderingContext2D.prototype.drawImage = function (...a) { if (a[0] instanceof HTMLVideoElement) window.__glass.frames++; return drawImage.apply(this, a) }
    })
    if (prepare) await page.addInitScript(prepare)
    await page.goto(app(`/title/${title.id}`))
    await page.getByRole(phone ? 'dialog' : 'region', { name: title.title, exact: true }).getByRole('button', { name: /^(Play|Resume)\b/ }).first().click()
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
  await other.getByRole('switch', { name: 'Liquid Glass' }).click({ force: true })
  await plain(a.pl)
  await other.getByRole('switch', { name: 'Liquid Glass' }).click({ force: true })
  await a.page.bringToFront()
  await a.wake()
  await glazed(a.pl)
  await other.getByRole('radiogroup', { name: 'Glass Preset' }).getByRole('radio', { name: 'Clear' }).click({ force: true })
  await expect.poll(() => a.page.evaluate((k) => JSON.parse(localStorage.getItem(k)).transparency, KEY)).toBe(100)
  await other.getByRole('button', { name: 'Reset to Default' }).click()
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
  await a.pl.getByRole('button', { name: 'Minimise to a Small Window' }).click()
  await expect(a.pl).toHaveAttribute('data-mode', 'mini')
  if (!phone) {
    await a.pl.hover()
    await expect(a.canvas).toBeVisible()
    await evidence(a.page, 'pg-corner')
    await a.page.getByRole('button', { name: 'More Actions' }).first().click()
    await a.page.getByRole('menuitem', { name: 'File Info' }).click()
    const card = a.page.getByRole('group', { name: 'Mini Player' })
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
  await expect(none.page.getByRole('switch', { name: 'Liquid Glass' })).toBeDisabled()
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

  step('pg-stall: a slow network that stops the film again and again leaves the glass, and it still reads each frame one time')
  const file = join(state.root, 'films', `${LONG} (2020)`, `${LONG} (2020).mkv`)
  mkdirSync(dirname(file), { recursive: true })
  const made = spawnSync('ffmpeg', ['-v', 'error', '-y', '-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=24:duration=150,noise=alls=30:allf=t', '-f', 'lavfi', '-i', 'sine=frequency=440:duration=150',
    '-c:v', 'libx264', '-preset', 'ultrafast', '-b:v', '8M', '-maxrate', '8M', '-bufsize', '8M', '-g', '48', '-pix_fmt', 'yuv420p', '-c:a', 'aac', file], { encoding: 'utf8' })
  if (made.status !== 0) throw new Error(`precondition: ffmpeg could not make ${LONG}: ${made.error?.message ?? made.stderr}`)
  await admin.post(`/api/v1/libraries/${films.id}/scan`)
  let long
  await expect.poll(async () => (long = (await admin.get(`/api/v1/libraries/${films.id}/titles`)).items.find((t) => t.title === LONG)) !== undefined, { timeout: 30_000 }).toBe(true)

  /** `window.__late`: frames that the video lost and that this small film does not lose by itself. They come on top of the real counts. */
  const losing = () => {
    window.__late = 0
    const { getVideoPlaybackQuality } = HTMLVideoElement.prototype
    HTMLVideoElement.prototype.getVideoPlaybackQuality = function () {
      const q = getVideoPlaybackQuality.call(this)
      window.__lose?.(q.totalVideoFrames)
      return { totalVideoFrames: q.totalVideoFrames + window.__late, droppedVideoFrames: q.droppedVideoFrames + window.__late }
    }
  }
  /** Plays with the controls hidden: what the video loses without the glass. */
  const bare = async (p) => {
    await p.from(5)
    await expect(p.pl).not.toHaveAttribute('data-up', /.*/, { timeout: 15_000 })
    await p.page.waitForTimeout(7000)
  }
  const stall = await player(losing, long)
  await bare(stall)
  await stall.page.evaluate((late) => {
    const v = document.querySelector('.pl video')
    window.__stops = 0
    let waits = false
    v.addEventListener('waiting', () => { waits = !v.seeking })
    // At the document, before the app hears it: those frames are lost before the film goes on.
    document.addEventListener('canplay', () => { if (waits) { window.__stops++; window.__late += late } waits = false }, true)
  }, LATE)
  const net = await stall.page.context().newCDPSession(stall.page)
  const speed = (kbit) => net.send('Network.emulateNetworkConditions', { offline: false, latency: kbit ? 80 : 0, downloadThroughput: kbit ? kbit * 125 : -1, uploadThroughput: -1 })
  await net.send('Network.enable')
  await speed(5000)
  await stall.from(105) // not loaded yet
  for (const until = Date.now() + 90_000; Date.now() < until && await stall.page.evaluate(() => window.__stops) < 5;) {
    await stall.wake()
    await expect(stall.canvas, 'the glass stays through a stop').toHaveCount(1)
    await stall.page.waitForTimeout(700)
  }
  const { stops, at } = await stall.page.evaluate(() => ({ stops: window.__stops, at: document.querySelector('.pl video').currentTime }))
  saveJson('pg-stall', { stops, at })
  expect(stops, 'the film stopped for data').toBeGreaterThanOrEqual(5)
  await speed(0)
  await stall.page.waitForTimeout(4000)
  await stall.wake()
  await glazed(stall.pl)
  const after = await stall.second()
  expect(after.film).toBeGreaterThan(10)
  expect(after.frames, 'one read for each film frame, also after a slow jump').toBeLessThanOrEqual(after.film + 3)
  saveJson('pg-stall', { stops, at, lost: await stall.page.evaluate(() => window.__late), after })
  await evidence(stall.page, 'pg-stall')
  await stall.page.context().close()

  step('pg-lost-frames: a film that loses a third of its frames only under the glass gives the plain buttons, and the next film tries again')
  const heavy = await player(() => {
    // As in a browser that does not tell the GPU's time: only the lost frames show that the glass is too slow.
    const { getExtension } = WebGL2RenderingContext.prototype
    WebGL2RenderingContext.prototype.getExtension = function (name) { return name.startsWith('EXT_disjoint_timer') ? null : getExtension.call(this, name) }
  }, long)
  await heavy.page.evaluate(losing)
  await heavy.page.evaluate(() => {
    let last = 0, draws = 0
    window.__lose = (total) => {
      if (window.__glass.draws > draws) window.__late += Math.round((total - last) / 2) // on top of the real ones: a third of all
      last = total
      draws = window.__glass.draws
    }
  })
  await bare(heavy)
  const begin = Date.now()
  while (await heavy.canvas.count() && Date.now() - begin < 30_000) { await heavy.wake(); await heavy.page.waitForTimeout(300) }
  await plain(heavy.pl)
  saveJson('pg-lost-frames', { ms: Date.now() - begin })
  await heavy.page.evaluate((hash) => { window.__lose = undefined; window.location.hash = hash }, `#/watch/${film.id}`)
  await expect.poll(() => heavy.video.evaluate((v) => v.duration)).toBeLessThan(30)
  await expect(heavy.pl).not.toHaveAttribute('data-opening', /.*/, { timeout: 30_000 })
  await heavy.wake()
  await glazed(heavy.pl)
  await heavy.page.context().close()
  rmSync(dirname(file), { recursive: true })
  await admin.post(`/api/v1/libraries/${films.id}/scan`)

  step('pg-prefs: the preview has the glass, and the page fits its window')
  const prefs = await open('viewer', phone ? { phone: true } : { viewport: { width: 1400, height: 1000 } })
  await prefs.goto(app('/preferences/player'))
  await prefs.locator('.pf-glass').scrollIntoViewIfNeeded()
  await expect(prefs.locator('.pf-glass')).toHaveAttribute('data-glass', '', { timeout: 15_000 })
  await expect(prefs.locator('.pf-stage-art[data-playing] .pf-glass')).toHaveCount(0, { timeout: 15_000 })
  expect(await prefs.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0)
  await evidence(prefs, 'pg-prefs')
}
