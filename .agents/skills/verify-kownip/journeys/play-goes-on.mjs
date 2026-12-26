// Feature map: features/play-goes-on.md. Play on a title that the person partly watched goes on at the saved place, and the
// next episode of a series keeps the subtitles and the speed that the person chose.
// Run after `launch --fresh`: node <skill>/bin/verify-kownip.mjs drive play-goes-on
import { spawnSync } from 'node:child_process'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const SHOW = 'Keep Show'
const LENGTH = 40
/** The subtitle tracks of each episode, in file order: the same language has another number, or is not there. */
const EPISODES = [['eng', 'ger'], ['ger', 'eng'], ['eng'], ['fre', 'eng', 'ger']]

function makeShow(root) {
  const dir = join(root, 'shows', SHOW, 'Season 01')
  mkdirSync(dir, { recursive: true })
  EPISODES.forEach((langs, i) => {
    const subs = langs.map((l) => {
      const f = join(root, `keep-${i}-${l}.srt`)
      writeFileSync(f, `1\n00:00:00,500 --> 00:00:${LENGTH - 1},000\n${l} line of episode ${i + 1}\n`)
      return f
    })
    const made = spawnSync('ffmpeg', ['-y', '-v', 'error', '-f', 'lavfi', '-i', `testsrc2=size=640x360:rate=24:duration=${LENGTH}`,
      '-f', 'lavfi', '-i', `sine=frequency=${300 + i * 100}:duration=${LENGTH}`, ...subs.flatMap((f) => ['-i', f]),
      '-map', '0:v', '-map', '1:a', ...subs.flatMap((_, n) => ['-map', `${n + 2}:s`]),
      '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-g', '48', '-c:a', 'aac', '-c:s', 'srt', '-metadata:s:a:0', 'language=jpn',
      ...langs.flatMap((l, n) => [`-metadata:s:s:${n}`, `language=${l}`, `-disposition:s:${n}`, '0']),
      join(dir, `${SHOW} - S01E0${i + 1}.mkv`)], { encoding: 'utf8' })
    if (made.status !== 0) throw new Error(`ffmpeg could not make episode ${i + 1}: ${made.error?.message ?? made.stderr}`)
  })
}

export default async function playGoesOn({ open, page: first, app, expect, step, evidence, saveJson, api, state, phone }) {
  if (!state.fresh) throw new Error('precondition: use launch --fresh')
  const admin = await api('admin')
  const libs = (await admin.get('/api/v1/libraries')).items
  const lib = (name) => libs.find((l) => l.name === name)
  const titles = async (name) => (await admin.get(`/api/v1/libraries/${lib(name).id}/titles`)).items
  let show = (await titles('Shows')).find((t) => t.title === SHOW)
  if (!show) {
    makeShow(state.root)
    await admin.post(`/api/v1/libraries/${lib('Shows').id}/scan`)
  }
  await expect.poll(async () => {
    show = (await titles('Shows')).find((t) => t.title === SHOW)
    if (!show) return 0
    return (await admin.get(`/api/v1/series/${show.id}/episodes`)).items.filter((e) => e.playable).length
  }, { message: 'the series is scanned', timeout: 60_000 }).toBe(EPISODES.length)
  const eps = (await admin.get(`/api/v1/series/${show.id}/episodes`)).items.sort((a, b) => a.number - b.number)
  const film = (await titles('Films')).find((t) => t.title === 'Track Test')

  const page = phone ? first : await open('viewer', { viewport: { width: 1400, height: 900 } })
  const viewer = await api('viewer')
  const player = page.getByLabel('Player', { exact: true }).and(page.locator('[data-mode]'))
  const video = player.locator('video')
  const v = (f) => video.evaluate(f)
  /** The answers of moss to a playback request, by item. */
  const asked = []
  page.on('response', async (r) => {
    const m = /\/api\/v1\/items\/([^/]+)\/playback$/.exec(new URL(r.url()).pathname)
    if (m && r.request().method() === 'POST' && r.ok()) asked.push({ id: m[1], body: r.request().postDataJSON(), tracks: (await r.json()).tracks })
  })
  const last = (id) => asked.findLast((a) => a.id === String(id))
  const started = async (id) => {
    await expect(page).toHaveURL(new RegExp(`#/watch/${id}\\b`), { timeout: 30_000 })
    await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 60_000 })
    await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 30_000 })
  }
  const wake = async () => {
    const box = await player.boundingBox()
    if (phone) { if (!(await player.getAttribute('data-up'))) await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2) } else await page.mouse.move(box.x + box.width / 2 + Math.random() * 20, box.y + box.height / 2)
    await expect(player).toHaveAttribute('data-up', /.*/)
  }
  const press = async (name) => { await wake(); await player.getByRole('button', { name }).click() }
  const subtitles = async (name) => {
    await press('Playback settings')
    const menu = page.getByRole('dialog', { name: 'Playback settings' })
    await menu.getByRole('tab', { name: 'Subtitles', exact: true }).click()
    await menu.getByRole('menuitemradio', { name }).click()
    await expect(menu, 'a pick closes the menu').toHaveCount(0)
  }
  /** The button, the picture and the element's own default all say `rate`. */
  const speedIs = async (rate) => {
    await expect(player.getByRole('button', { name: 'Playback speed' })).toHaveText(`${rate}×`)
    await expect.poll(() => v((x) => [x.playbackRate, x.defaultPlaybackRate])).toEqual([rate, rate])
  }
  /** The liquid glass of the buttons goes on with the picture: one canvas, one read for each new film frame, whatever the speed. */
  const glassGoesOn = async (name) => {
    await wake()
    await expect(player, 'the glass is drawn').toHaveAttribute('data-glass', '', { timeout: 15_000 })
    await expect(player.locator('.pl-glass > canvas')).toHaveCount(1)
    const count = () => v((x) => ({ read: window.__filmReads, film: x.getVideoPlaybackQuality().totalVideoFrames }))
    const a = await count()
    await page.waitForTimeout(1000)
    const b = await count()
    const second = { read: b.read - a.read, film: b.film - a.film }
    saveJson(`${name}.glass`, second)
    expect(second.read, 'the glass follows the film').toBeGreaterThan(10)
    expect(second.read, 'one read for each film frame').toBeLessThanOrEqual(second.film + 2)
  }
  const line = (n) => expect.poll(() => last(eps[n].id)?.tracks.subtitle ?? 0, { message: `the subtitle track of episode ${n + 1}` })
  const next = async (n) => { await press(/^Next episode/); await started(eps[n].id) }

  await page.addInitScript(() => { // counts only: how often a canvas reads the film
    window.__filmReads = 0
    const { drawImage } = CanvasRenderingContext2D.prototype
    CanvasRenderingContext2D.prototype.drawImage = function (...a) { if (a[0] instanceof HTMLVideoElement) window.__filmReads++; return drawImage.apply(this, a) }
  })

  step('gk-pick: in episode 1 the viewer picks German and 1.25x')
  await page.goto(app(`/watch/${eps[0].id}?title=One&t=0`))
  await started(eps[0].id)
  await subtitles(/German/)
  await press('Playback speed')
  await speedIs(1.25)
  await line(0).toBe(2)
  await glassGoesOn('gk-pick')
  await wake()
  await evidence(page, 'gk-pick')

  step('gk-next: episode 2 starts with its German track, which has another number, at 1.25x')
  await next(1)
  await line(1).toBe(1)
  await speedIs(1.25)
  await glassGoesOn('gk-next')
  await wake()
  await evidence(page, 'gk-next')

  step('gk-none: episode 3 has no German: the usual choice, and no message')
  await next(2)
  expect(last(eps[2].id).body.subtitle_track).toBeUndefined()
  expect(last(eps[2].id).body.preferences).toBeUndefined()
  await expect(player.getByText(/server has no subtitles|another subtitle/)).toHaveCount(0)
  await speedIs(1.25)
  await evidence(page, 'gk-none')

  step('gk-again: episode 4 has German again, by Up Next this time')
  await v((x) => { x.currentTime = x.duration - 0.6 })
  await player.getByRole('button', { name: 'Play now' }).click({ timeout: 20_000 })
  await started(eps[3].id)
  await line(3).toBe(3)
  await speedIs(1.25)
  await glassGoesOn('gk-again')
  await evidence(page, 'gk-again')

  step('gk-reload: a reload of the player page keeps both')
  asked.length = 0
  await page.reload()
  await started(eps[3].id)
  await line(3).toBe(3)
  await speedIs(1.25)
  saveJson('gk-asked', asked)

  step('gk-off: off stays off')
  await subtitles('Off')
  await press(/^Previous episode/)
  await started(eps[2].id)
  expect(last(eps[2].id).body.preferences?.subtitle_mode).toBe('off')

  step('gk-other: a film after it plays at normal speed with its own subtitles')
  await page.goto(app(`/title/${film.id}`))
  const start = async (id, name = /^(Play|Resume)\b/, scope = page) => { await scope.getByRole('button', { name }).first().click(); await started(id) }
  const onTitle = (name) => page.getByRole(phone ? 'dialog' : 'region', { name, exact: true })
  // The episode went on in the corner: Play replaces it there, and the corner opens the player page.
  await onTitle('Track Test').getByRole('button', { name: /^(Play|Resume)\b/ }).first().click()
  await expect.poll(() => last(film.id), { message: 'the film is asked for' }).toBeTruthy()
  await expect(player).toHaveAttribute('data-mode', 'mini')
  await expect.poll(() => v((x) => [x.playbackRate, x.defaultPlaybackRate])).toEqual([1, 1])
  if (phone) await onTitle('Track Test').getByRole('button', { name: 'Open player' }).first().click()
  else {
    await player.hover()
    await player.getByRole('button', { name: 'Open player' }).click()
  }
  await started(film.id)
  await speedIs(1)
  expect(last(film.id).body.preferences).toBeUndefined()

  step('gk-stream: another audio track is a new stream, and the speed stays')
  await press('Playback speed')
  await speedIs(1.25)
  await press('Playback settings')
  const menu = page.getByRole('dialog', { name: 'Playback settings' })
  await menu.getByRole('tab', { name: 'Audio', exact: true }).click()
  const requests = asked.length
  const track = last(film.id).tracks.audio
  // An earlier drive of this run can have saved a track for the film: pick one that is not the current one.
  await menu.locator('[role="menuitemradio"][aria-checked="false"]').last().click()
  await expect.poll(() => asked.length, { message: 'moss is asked for another stream' }).toBeGreaterThan(requests)
  await expect.poll(() => last(film.id).tracks.audio).not.toBe(track)
  await expect.poll(() => v((x) => x.readyState), { timeout: 30_000 }).toBeGreaterThan(2)
  await speedIs(1.25)
  await evidence(page, 'gk-stream')

  /** Home, loaded again: no player is left that could save a place. */
  const home = async () => { await page.goto(app('/')); await page.reload(); await expect(page.locator('video')).toHaveCount(0) }
  // The saved place. The film is 20 s long: 8 s is partly watched.
  const place = (id, s, length) => viewer.put(`/api/v1/items/${id}/progress`, { position_ms: s * 1000, duration_ms: length * 1000 })
  const at = async (s) => { const t = await v((x) => x.currentTime); expect(t, 'where the picture is').toBeGreaterThanOrEqual(s - 0.5); expect(t).toBeLessThan(s + 6) }
  // A card of an ordinary Home row. The Continue row and the hero show the progress and always went on at its place.
  const shelfPlay = (p, id) => p.locator(`[data-card$=":${id}"]`).filter({ hasNot: p.locator('.hm-bar-progress') }).getByRole('button', { name: /^Play / }).first()
  step('gp-card: Play on a card goes on at the saved place')
  await home()
  await place(film.id, 8, 20)
  if (!phone) {
    await home()
    await page.reload()
    const card = shelfPlay(page, film.id)
    await card.scrollIntoViewIfNeeded()
    await card.hover({ force: true })
    await evidence(page, 'gp-card')
    await card.click()
    await started(film.id)
    await at(8)
    await evidence(page, 'gp-card-playing')
  }

  step('gp-title: Play on the title page goes on, and Play from beginning starts at 0')
  await home()
  await place(film.id, 8, 20)
  await page.goto(app(`/title/${film.id}`))
  await page.reload()
  // A film's button says Resume on a phone, and Play with the time left on a wide page.
  await start(film.id, phone ? /^Resume/ : /^Play .*left/, onTitle('Track Test'))
  await at(8)
  await home()
  await place(film.id, 8, 20)
  await page.goto(app(`/title/${film.id}`))
  await page.reload()
  const again = onTitle('Track Test').getByRole('button', { name: 'Play from beginning' })
  await expect(again).toBeVisible()
  await evidence(page, 'gp-title-film')
  await again.click()
  await started(film.id)
  await at(0)
  // The series' page has it for the next episode to watch.
  await home()
  await viewer.put(`/api/v1/items/${eps[0].id}/progress`, { position_ms: LENGTH * 1000, duration_ms: LENGTH * 1000, watched: true })
  await place(eps[1].id, 12, LENGTH)
  await page.goto(app(`/title/${show.id}`))
  await page.reload()
  await expect(onTitle('Keep Show').getByRole('button', { name: /^Resume S1·E2/ })).toBeVisible()
  await evidence(page, 'gp-title-series')
  // The first one on the page is the title's own. A row of the list has one too.
  await onTitle('Keep Show').getByRole('button', { name: 'Play from beginning' }).first().click()
  await started(eps[1].id)
  await at(0)

  step('gp-series: Play on a series card plays the next episode to watch at its own place; the step to another starts at 0')
  await home()
  await viewer.put(`/api/v1/items/${eps[0].id}/progress`, { position_ms: LENGTH * 1000, duration_ms: LENGTH * 1000, watched: true })
  for (const e of [eps[2], eps[3]]) await viewer.del(`/api/v1/items/${e.id}/progress`).catch(() => {})
  await place(eps[2].id, 15, LENGTH)
  await place(eps[1].id, 12, LENGTH)
  if (!phone) {
    await home()
    await page.reload()
    const card = shelfPlay(page, show.id)
    await card.scrollIntoViewIfNeeded()
    await card.hover({ force: true })
    await card.click()
  } else await page.goto(app(`/watch/${eps[1].id}?title=Two`))
  await started(eps[1].id)
  await at(12)
  await next(2)
  await at(0)

  if (phone) return
  step('gp-room: in a Watch Party, the host\'s Play asks for the place and starts the room there')
  const host = await open('admin', { viewport: { width: 1400, height: 900 } })
  await admin.put(`/api/v1/items/${film.id}/progress`, { position_ms: 8000, duration_ms: 20_000 })
  await host.goto(app('/watch-party'))
  const create = host.getByRole('button', { name: 'Create room' })
  await create.click()
  await create.click()
  await expect(host.locator('.dk-plist li')).toHaveCount(1)
  await host.evaluate(() => { location.hash = '#/' })
  const card = shelfPlay(host, film.id)
  await card.scrollIntoViewIfNeeded()
  await card.hover({ force: true })
  await card.click()
  await evidence(host, 'gp-room-question')
  await host.getByRole('button', { name: 'From 0:08' }).click()
  await expect(host.locator('video')).toHaveCount(1, { timeout: 30_000 })
  await expect.poll(() => host.locator('video').evaluate((x) => x.currentTime), { timeout: 30_000 }).toBeGreaterThan(7)
  saveJson('gp-room', await admin.get('/api/v1/watch-party/rooms/current'))
  await expect(host.locator('.pl')).not.toHaveAttribute('data-boot', /.*/, { timeout: 30_000 })
  await evidence(host, 'gp-room')
}
