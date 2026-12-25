// Feature map: features/player-seek.md. Seek interval preference and all 3 seek methods (buttons, double-tap/click, keyboard) + miniplayer.
// Run: node <skill>/bin/verify-kownip.mjs drive player-seek [--phone]
import { spawnSync } from 'node:child_process'
import { mkdirSync, rmSync } from 'node:fs'
import { join } from 'node:path'

const PLAYBACK = '/api/v1/me/preferences/playback'

/** The film of a run on a copy of the data: about 63 s long. */
const COPY = { movie: 'The Biggest Little Farm: The Return', query: 'biggest little' }
/** The film that the journey makes on a fresh install, whose own films are 20 s long: too short for jumps of 30 s. */
const MADE = { movie: 'Long Film', query: 'long film' }

/** The journey starts at 10 s whatever a drive before it left, and leaves 10 s and no film of its own, also when it fails. */
export default async function playerSeek(run) {
  const { api, state, step } = run
  const [admin, viewer] = [await api('admin'), await api('viewer')]
  const tenSeconds = async () => viewer.put(PLAYBACK, { value: { version: 1, ...(await viewer.get(PLAYBACK).catch(() => ({}))).value, seek_seconds: 10 } })
  await tenSeconds()
  if (!state.fresh) {
    try { await seek({ ...run, ...COPY }) } finally { await tenSeconds() }
    return
  }
  const films = (await admin.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const dir = join(state.root, 'films', `${MADE.movie} (2019)`)
  /** Scans the films until the library has the made film, or has it no more. */
  const scan = async (there) => {
    await admin.post(`/api/v1/libraries/${films.id}/scan`)
    for (let i = 0; (await admin.get(`/api/v1/libraries/${films.id}/titles`)).items.some((t) => t.title === MADE.movie) !== there; i++) {
      if (i > 100) throw new Error(`the scan ${there ? 'did not find' : 'still has'} ${MADE.movie} after 30 s`)
      await new Promise((done) => setTimeout(done, 300))
    }
  }
  step(`make ${MADE.movie}, 65 s long`)
  mkdirSync(dir, { recursive: true })
  try {
    const made = spawnSync('ffmpeg', ['-v', 'error', '-y', '-f', 'lavfi', '-i', 'testsrc=size=640x360:rate=24:duration=65', '-f', 'lavfi', '-i', 'sine=frequency=440:duration=65',
      '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-shortest', join(dir, `${MADE.movie} (2019).mp4`)], { encoding: 'utf8' })
    if (made.status !== 0) throw new Error(`ffmpeg could not make ${MADE.movie}: ${made.error?.message ?? made.stderr}`)
    await scan(true)
    await seek({ ...run, ...MADE })
  } finally {
    await tenSeconds()
    rmSync(dir, { recursive: true, force: true })
    await scan(false)
  }
}

async function seek({ page, app, expect, step, evidence, saveJson, phone, movie, query }) {
  const tapAt = async (x, y) => {
    if (phone) await page.touchscreen.tap(x, y)
    else await page.mouse.click(x, y)
  }
  const clickParked = async () => {
    await page.mouse.down()
    await page.mouse.up()
  }
  const doubleTapAt = async (x, y, parked = false) => {
    const act = parked && !phone ? clickParked : () => tapAt(x, y)
    await act()
    await page.waitForTimeout(60)
    await act()
  }

  step('seek-pref-set: search for Seek interval, set 15 s, and verify reload persistence')
  await page.goto(app('/search?q=seek'))
  const settingHit = page.getByRole('button', { name: /Seek interval/ }).first()
  await expect(settingHit).toBeVisible()
  await settingHit.click()
  await expect(page).toHaveURL(/#\/preferences\/player\?tab=video&setting=seek-seconds$/)
  const spotlight = page.getByRole('dialog', { name: 'Setting: Seek interval' })
  await expect(spotlight).toBeVisible()
  await expect(page.locator('[data-setting="seek-seconds"][data-spot-target]')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(spotlight).toBeHidden()

  const group = page.getByRole('radiogroup', { name: 'Seek interval' })
  await expect(group.getByRole('radio', { name: '10 s' })).toBeEnabled()
  await expect(group.getByRole('radio', { name: '10 s' })).toBeChecked()
  const [put15Res] = await Promise.all([
    page.waitForResponse((r) => r.url().includes('/api/v1/me/preferences/playback') && r.request().method() === 'PUT'),
    group.getByRole('radio', { name: '15 s' }).click({ force: true }),
  ])
  if (!put15Res.ok()) throw new Error(`PUT playback failed: ${put15Res.status()}`)
  const put15Body = await put15Res.json()
  saveJson('seek-pref-set.playback', put15Body)
  if (put15Body.value?.seek_seconds !== 15) throw new Error(`expected seek_seconds 15, got ${JSON.stringify(put15Body)}`)
  await expect(group.getByRole('radio', { name: '15 s' })).toBeChecked()
  await evidence(page, 'seek-pref-set')

  await page.reload()
  const reloadedGroup = page.getByRole('radiogroup', { name: 'Seek interval' })
  await expect(reloadedGroup.getByRole('radio', { name: '15 s' })).toBeEnabled()
  await expect(reloadedGroup.getByRole('radio', { name: '15 s' })).toBeChecked()

  step('seek-buttons: open movie, verify 15 s Back/Forward buttons, and verify footer shield')
  await page.goto(app(`/search?q=${encodeURIComponent(query)}`))
  await page.getByRole('region', { name: 'In your library', exact: true }).getByRole('button', { name: new RegExp(`^${movie}`) }).first().click()
  // A search hit opens its details dialog; the Open link goes to the title page (since 8340a2bc).
  // On a phone the dialog is a bottom sheet, and only a tap opens the link (features/title-actions.md, Gotchas).
  const openLink = page.getByRole('dialog').getByRole('link', { name: 'Open', exact: true })
  await (phone ? openLink.tap() : openLink.click())
  await expect(page).toHaveURL(/#\/title\/[^/?]+/)
  const playBtn = page.getByRole('button', { name: /^(Play|Resume|Continue)/ }).first()
  await expect(playBtn).toBeVisible()
  await playBtn.click()
  await expect(page).toHaveURL(/#\/watch\/[^/?]+/)

  const player = page.getByLabel('Player', { exact: true })
  const video = player.locator('video')
  await expect(player).toBeVisible()
  await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 30_000 })
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 15_000 })

  const box = await video.boundingBox()
  if (!box) throw new Error('missing video bounding box')
  const rightX = box.x + box.width * 0.78
  const leftX = box.x + box.width * 0.22
  const midX = box.x + box.width * 0.5
  const midY = box.y + box.height * 0.5

  const ensureControlsUp = async () => {
    if ((await player.getAttribute('data-up')) === null) {
      if (phone) await page.touchscreen.tap(midX, midY)
      else await page.mouse.move(midX, midY)
      await expect(player).toHaveAttribute('data-up', /.*/)
    }
  }
  await ensureControlsUp()

  const backBtn = player.getByRole('button', { name: 'Back 15 seconds' })
  const fwdBtn = player.getByRole('button', { name: 'Forward 15 seconds' })
  await expect(backBtn).toBeVisible()
  await expect(fwdBtn).toBeVisible()
  /** The controls hide by themselves after some seconds with no touch, also while a slow computer is between two steps. */
  const press = async (btn) => {
    await ensureControlsUp()
    await btn.click()
  }

  // Normalize position into [15, 28] s (desktop leaves resume progress on the movie for --phone).
  for (let i = 0; i < 4; i++) {
    const t = await video.evaluate((v) => v.currentTime)
    if (t >= 15 && t <= 28) break
    if (t < 15) await press(fwdBtn)
    else await press(backBtn)
    await page.waitForTimeout(150)
  }
  await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 10_000 }).toBeGreaterThanOrEqual(14)
  await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 10_000 }).toBeLessThanOrEqual(30)

  // Verify button skip both directions.
  const beforeBtnFwd = await video.evaluate((v) => v.currentTime)
  await press(fwdBtn)
  await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 10_000 }).toBeGreaterThanOrEqual(beforeBtnFwd + 12)
  const beforeBtnBack = await video.evaluate((v) => v.currentTime)
  await press(backBtn)
  await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 10_000 }).toBeLessThanOrEqual(beforeBtnBack - 10)

  // Clicking/tapping 6 px above the Seek slider or near the bottom edge underneath it must not pause or hide controls.
  // Since 2026-12-17 a mouse click on the picture never pauses, so the real checks are: the video still plays (read
  // from the element, not from the Pause button, which stays in the DOM while the controls fade) and data-up stays.
  await ensureControlsUp()
  const seekBox = await player.getByRole('slider', { name: 'Seek' }).boundingBox()
  if (!seekBox) throw new Error('missing seek slider bounding box')
  await tapAt(seekBox.x + seekBox.width * 0.5, seekBox.y - 6)
  await tapAt(seekBox.x + seekBox.width * 0.5, box.y + box.height - 8)
  await page.waitForTimeout(450)
  expect(await video.evaluate((v) => v.paused), 'the video still plays').toBe(false)
  await expect(player).toHaveAttribute('data-up', /.*/)

  // Park desktop cursor on rightX before waiting for controls to hide so no mousemove wakes controls during double-click.
  if (!phone) await page.mouse.move(rightX, midY)
  await expect(player).not.toHaveAttribute('data-up', /.*/, { timeout: 8_000 })

  step('seek-double-right: 2 clicks/taps seek +15s and 4 clicks/taps (2 pairs) seek +30s')
  // The app counts taps within 400 ms of each other, and adds the pairs within 900 ms. So the four go out with nothing between
  // them, and the page itself writes down what the picture says when each one comes.
  await page.evaluate(() => {
    window.__hops = []
    document.addEventListener('click', () => window.__hops.push({ at: Math.round(performance.now()), says: document.querySelector('.pl-side-hop, .pl-tally')?.textContent ?? '' }), true)
  })
  const beforeRight = await video.evaluate((v) => v.currentTime)
  await doubleTapAt(rightX, midY, true)
  await page.waitForTimeout(60)
  await doubleTapAt(rightX, midY, true)
  const sideHop = page.locator('.pl-side-hop')
  await expect(sideHop).toHaveText('+30s')
  await expect(sideHop).toHaveAttribute('data-dir', '1')
  // A double tap leaves the controls as they were. On a slow computer the 1st or 3rd tap can be alone for TAP_ACT_MS (200 ms) and
  // bring them up, with the total between the buttons (.pl-tally): the tap after it puts them down again.
  await expect(player).not.toHaveAttribute('data-up', /.*/)
  await evidence(page, 'seek-double-right')
  // The 3rd tap starts a new pair and does not seek yet: the 4th still finds the +15s of the first pair.
  const hops = await page.evaluate(() => window.__hops)
  saveJson('seek-double-right.hops', hops)
  expect(hops.map((h) => h.says)).toEqual(['', '', '+15s', '+15s'])
  await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 10_000 }).toBeGreaterThanOrEqual(beforeRight + 24)

  step('seek-double-left: double-tap/click left side seeks -15s with controls hidden')
  await expect(sideHop).toBeHidden({ timeout: 5_000 })
  if (!phone) {
    await page.mouse.move(leftX, midY)
    await expect(player).toHaveAttribute('data-up', /.*/)
    await expect(player).not.toHaveAttribute('data-up', /.*/, { timeout: 8_000 })
  }
  const beforeLeft = await video.evaluate((v) => v.currentTime)
  await doubleTapAt(leftX, midY, true)
  await expect(sideHop).toBeVisible()
  await expect(sideHop).toHaveAttribute('data-dir', '-1')
  await expect(sideHop).toHaveText('−15s')
  await expect(player).not.toHaveAttribute('data-up', /.*/)
  await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 10_000 }).toBeLessThanOrEqual(beforeLeft - 10)
  await evidence(page, 'seek-double-left')

  if (!phone) {
    step('seek-keyboard: ArrowRight/ArrowLeft, l/j, and "?" shortcuts list use 15 s')
    await expect(sideHop).toBeHidden({ timeout: 5_000 })
    const tally = player.locator('.pl-tally')

    const beforeArrowR = await video.evaluate((v) => v.currentTime)
    await page.keyboard.press('ArrowRight')
    await expect(player).toHaveAttribute('data-up', /.*/)
    await expect(tally).toBeVisible()
    await expect(tally).toHaveAttribute('data-dir', '1')
    await expect(tally).toHaveText('+15s')
    await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 10_000 }).toBeGreaterThanOrEqual(beforeArrowR + 12)

    await expect(tally).toBeHidden({ timeout: 5_000 })
    const beforeArrowL = await video.evaluate((v) => v.currentTime)
    await page.keyboard.press('ArrowLeft')
    await expect(tally).toBeVisible()
    await expect(tally).toHaveAttribute('data-dir', '-1')
    await expect(tally).toHaveText('−15s')
    await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 10_000 }).toBeLessThanOrEqual(beforeArrowL - 10)
    await evidence(page, 'seek-keyboard')

    await expect(tally).toBeHidden({ timeout: 5_000 })
    const beforeL = await video.evaluate((v) => v.currentTime)
    await page.keyboard.press('l')
    await expect(tally).toHaveText('+15s')
    await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 10_000 }).toBeGreaterThanOrEqual(beforeL + 12)

    await expect(tally).toBeHidden({ timeout: 5_000 })
    const beforeJ = await video.evaluate((v) => v.currentTime)
    await page.keyboard.press('j')
    await expect(tally).toHaveText('−15s')
    await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 10_000 }).toBeLessThanOrEqual(beforeJ - 10)

    await page.keyboard.press('?')
    const shortcuts = page.getByRole('dialog', { name: 'Keyboard shortcuts' })
    await expect(shortcuts).toBeVisible()
    await expect(shortcuts.getByText('Back or forward 15 seconds')).toHaveCount(2)
    await page.keyboard.press('?')
    await expect(shortcuts).toBeHidden()
  }

  step('seek-mini: miniplayer skip buttons seek by 15 s')
  await ensureControlsUp()
  await player.getByRole('button', { name: 'Minimise to a small window' }).click()
  await expect(player).toHaveAttribute('data-mode', 'mini')
  if (phone) { // the title sheet is under the card: close it, so the controls are in the player again
    await page.keyboard.press('Escape')
    await expect(page.locator('dialog[open]')).toHaveCount(0)
  } else await player.hover()
  const miniBack = player.getByRole('button', { name: 'Back 15 seconds' })
  await expect(miniBack).toBeVisible()
  await expect(player.getByRole('button', { name: 'Forward 15 seconds' })).toBeVisible()
  const beforeMini = await video.evaluate((v) => v.currentTime)
  await miniBack.click()
  await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 10_000 }).toBeLessThanOrEqual(beforeMini - 10)
  await evidence(page, 'seek-mini')
  await player.getByRole('button', { name: 'Open player' }).click()
  await expect(player).toHaveAttribute('data-mode', 'full')
  await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 30_000 })
  await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 15_000 })

  step('seek-pref-restore: leave player and restore Seek interval to 10 s')
  await ensureControlsUp()
  await player.getByRole('button', { name: 'Back', exact: true }).click()
  await page.goto(app('/preferences/player'))
  const restoredGroup = page.getByRole('radiogroup', { name: 'Seek interval' })
  await expect(restoredGroup.getByRole('radio', { name: '15 s' })).toBeEnabled()
  const [put10Res] = await Promise.all([
    page.waitForResponse((r) => r.url().includes('/api/v1/me/preferences/playback') && r.request().method() === 'PUT'),
    restoredGroup.getByRole('radio', { name: '10 s' }).click({ force: true }),
  ])
  if (!put10Res.ok()) throw new Error(`PUT playback restore failed: ${put10Res.status()}`)
  const put10Body = await put10Res.json()
  saveJson('seek-pref-restore.playback', put10Body)
  if (put10Body.value?.seek_seconds !== 10) throw new Error(`expected seek_seconds 10, got ${JSON.stringify(put10Body)}`)
  await expect(restoredGroup.getByRole('radio', { name: '10 s' })).toBeChecked()
  await evidence(page, 'seek-pref-restore')
}
