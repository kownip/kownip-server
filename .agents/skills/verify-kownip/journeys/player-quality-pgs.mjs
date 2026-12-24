// Feature map: features/player-quality-pgs.md. The Video quality tab names the file's own picture by its resolution
// ("4K", tag "Original"), and a PGS subtitle track is drawn in the browser by libpgs, in time with the video.
// Run: node <skill>/bin/verify-kownip.mjs drive player-quality-pgs
const FILM = 'The Biggest Little Farm: The Return'
const FILM_QUERY = 'biggest little farm'
const SERIES = 'SPY x FAMILY'
const SEASON = 2
const EPISODE = 1
const PGS_TRACK = 6 // "PGS / Main", English, in SPY x FAMILY (2022) - S02E01.mkv
const PLAYBACK = /\/api\/v1\/items\/[^/]+\/playback$/

export default async function playerQualityPgs({ page, app, expect, step, evidence, saveJson, api, phone }) {
  const viewer = await api('viewer')
  // The Preferences side menu has a link named "Player" too; the player itself is the one with `data-mode`.
  const player = page.getByLabel('Player', { exact: true }).and(page.locator('[data-mode]'))
  const video = player.locator('video')
  /** Each option as [label, tag or null, checked]. */
  const options = (tab) => page.getByRole('tabpanel', { name: tab }).getByRole('menuitemradio').evaluateAll((els) =>
    els.map((o) => [o.querySelector('.pm-opt-label')?.textContent ?? '', o.querySelector('.pm-opt-badge')?.textContent ?? null, o.getAttribute('aria-checked') === 'true']))
  const openTab = async (tab) => {
    await wake(page) // the controls come up on a mouse move
    await player.getByRole('button', { name: 'Playback settings' }).click()
    await page.getByRole('tab', { name: tab }).click()
    await expect(page.getByRole('tabpanel', { name: tab })).toBeVisible()
  }
  const started = async () => {
    await expect(player).not.toHaveAttribute('data-boot', /.*/, { timeout: 60_000 })
    await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 30_000 })
  }
  const closePlayer = async () => {
    if (!(await player.count())) return
    await wake(page)
    await player.getByRole('button', { name: 'Back', exact: true }).click({ force: true })
    await expect(player).toHaveCount(0)
  }

  // A saved Preferred quality (a preset) would start the film on it, and then `Automatic` is not the checked row: start from none.
  await viewer.del('/api/v1/me/preferences/playback').catch(() => {})

  step('pq-4k: a 4K film names its own picture "4K", tagged Original only while its video plays as it is')
  if (!phone) await page.setViewportSize({ width: 1280, height: 720 })
  await page.goto(app(`/search?q=${encodeURIComponent(FILM_QUERY)}`))
  await page.getByRole('region', { name: 'In your library', exact: true }).getByRole('button', { name: new RegExp(`^${FILM}`) }).first().click()
  // A search hit opens its details dialog; the Open link goes to the title page (since 8340a2bc).
  await page.getByRole('dialog').getByRole('link', { name: 'Open', exact: true })[phone ? 'tap' : 'click']()
  await expect(page).toHaveURL(/#\/title\/[^/?]+/)
  const filmAnswer = page.waitForResponse((r) => PLAYBACK.test(r.url()) && r.request().method() === 'POST')
  await page.getByRole('button', { name: /^(Play|Resume|Continue)/ }).first().click()
  const film = await (await filmAnswer).json()
  saveJson('pq-4k.playback', film)
  await started()
  await openTab('Video quality')
  const filmOptions = await options('Video quality')
  saveJson('pq-4k.options', filmOptions)
  await evidence(page, 'pq-4k')
  const videoAsIs = (film.processing?.video ?? film.mode) === 'remux'
  expect(filmOptions, 'Automatic first, then the file at 4K and each preset under it').toEqual([
    ['Automatic', null, true], ['4K', videoAsIs ? 'Original' : null, false], ['1080p', null, false], ['720p', null, false], ['480p', null, false],
  ])
  await page.getByRole('tabpanel', { name: 'Video quality' }).getByRole('menuitemradio').first().click() // closes the menu, no change
  await closePlayer()

  step('pq-1080: a 1080p episode names its own picture "1080p" and offers no 1080p preset under it')
  const { items: hits } = await viewer.get(`/api/v1/search?q=${encodeURIComponent(SERIES)}&kind=series`)
  const series = hits.find((h) => h.kind === 'series' && h.title.startsWith(SERIES))
  if (!series) throw new Error(`precondition: no series ${SERIES} in the data (features/player-quality-pgs.md)`)
  const { items } = await viewer.get(`/api/v1/series/${series.id}/episodes`)
  const ep = items.find((e) => e.season_number === SEASON && e.number === EPISODE && e.files?.length)
  if (!ep) throw new Error(`precondition: ${SERIES} S${SEASON} E${EPISODE} needs a file`)
  await viewer.del(`/api/v1/items/${ep.id}/progress`).catch(() => {}) // start at 0 on every run
  // A pick in the player is saved for the episode, so the next run would start with PGS on and its pick change nothing.
  await viewer.del(`/api/v1/me/preferences/item-subtitle-${ep.id}`).catch(() => {})
  const epAnswer = page.waitForResponse((r) => PLAYBACK.test(r.url()) && r.request().method() === 'POST')
  if (phone) { // on a phone a row of the list opens the episode's sheet: go to the player at once
    await page.goto(app(`/watch/${ep.id}`))
  } else {
    await page.goto(app(`/title/${series.id}`))
    const list = page.getByRole('region', { name: 'Episodes' })
    await list.getByRole('group', { name: 'Season' }).getByRole('button', { name: new RegExp(`^Season ${SEASON}\\b`) }).click()
    await list.getByRole('button', { name: `Play ${ep.title}` }).click()
  }
  await expect(page).toHaveURL(new RegExp(`#/watch/${ep.id}`))
  saveJson('pq-1080.playback', await (await epAnswer).json())
  await started()
  await openTab('Video quality')
  const epOptions = await options('Video quality')
  saveJson('pq-1080.options', epOptions)
  await evidence(page, 'pq-1080')
  expect(epOptions, 'Automatic first, then the file at 1080p as it is, and each preset under it').toEqual([
    ['Automatic', null, true], ['1080p', 'Original', false], ['720p', null, false], ['480p', null, false],
  ])

  step('pgs-menu: the Subtitles tab shows each format as a tag; the PGS track is not "burned in"')
  await page.getByRole('tab', { name: 'Subtitles' }).click()
  const subs = await options('Subtitles')
  saveJson('pgs-menu.options', subs)
  await evidence(page, 'pgs-menu')
  expect(subs.filter(([label]) => /[[\]]/.test(label)), 'no label holds brackets').toEqual([])
  expect(subs.filter(([label]) => /burned in/.test(label)), 'a Matroska PGS track is drawn, not burned in').toEqual([])
  const pgsRows = subs.filter(([label, tag]) => label === 'English' && tag === 'PGS')
  expect(pgsRows, 'one English PGS row, not picked yet').toEqual([['English', 'PGS', false]])

  step('pgs-pick: the pick asks moss for the track itself; moss answers with its segments')
  const pickReq = page.waitForRequest((r) => PLAYBACK.test(r.url()) && r.method() === 'POST')
  const pickRes = page.waitForResponse((r) => PLAYBACK.test(r.url()) && r.request().method() === 'POST')
  const supRes = page.waitForResponse((r) => /\/seg-\d+-t\d+\.sup(\?|$)/.test(r.url()), { timeout: 60_000 })
  await page.getByRole('tabpanel', { name: 'Subtitles' }).getByRole('menuitemradio')
    .filter({ has: page.locator('.pm-opt-badge', { hasText: /^PGS$/ }) })
    .filter({ has: page.locator('.pm-opt-label', { hasText: /^English$/ }) }).click()
  const body = (await pickReq).postDataJSON()
  const answer = await (await pickRes).json()
  saveJson('pgs-pick.request', body)
  saveJson('pgs-pick.playback', answer)
  expect(body.subtitle_track, 'asked as a track').toBe(PGS_TRACK)
  expect(body.burn_subtitle, 'not burned in').toBeUndefined()
  expect(answer.subtitle?.format).toBe('pgs')
  expect(answer.subtitle?.segments?.segment_url).toMatch(new RegExp(`/seg-\\{index\\}-t${PGS_TRACK}\\.sup$`))
  expect(answer.transcode_reason, 'no transcode for the subtitles').not.toBe('burn_subtitle')
  const first = await supRes
  expect(first.status()).toBe(200)
  const { sets, bytes } = await wholeTrack(page, first.url(), answer.subtitle.segments)
  saveJson('pgs-pick.sup', { bytes, displaySets: sets })
  expect(sets.length, 'the .sup holds display sets').toBeGreaterThan(10)

  step('pgs-draw: the canvas sits right after the video, and a subtitle shows while one is due')
  const canvas = player.locator('canvas.pl-pgs')
  await expect(canvas).toHaveCount(1, { timeout: 30_000 })
  expect(await canvas.evaluate((c) => c.previousElementSibling?.tagName), 'under the controls, over the video').toBe('VIDEO')
  // Each span between two display sets either shows a picture or shows nothing. Take one of each that lasts 2 s or
  // more: a click on the seek bar lands within about a second (one pixel is about 1.2 s of a 24-minute episode).
  const spans = sets.slice(0, -1).map((s, i) => ({ from: s.t, to: sets[i + 1].t, shows: s.objects > 0 })).filter((s) => s.to - s.from >= 2)
  const shown = spans.find((s) => s.shows)
  const blank = spans.find((s) => !s.shows && s.from > (shown?.to ?? 0))
  if (!shown || !blank) throw new Error('precondition: the track needs a subtitle and, after it, a gap, of 2 s each')
  saveJson('pgs-draw.spans', { shown, blank })
  await seekTo(page, player, video, (shown.from + shown.to) / 2)
  await expect.poll(() => inked(canvas), { timeout: 15_000, message: 'pixels on the canvas while a subtitle is due' }).toBeGreaterThan(200)
  await page.mouse.move(5, 5)
  await evidence(page, 'pgs-draw')

  step('pgs-sync: in a gap between subtitles the canvas is empty again')
  await seekTo(page, player, video, (blank.from + blank.to) / 2)
  await expect.poll(() => inked(canvas), { timeout: 15_000, message: 'no pixels in a gap' }).toBe(0)
  await page.mouse.move(5, 5)
  await evidence(page, 'pgs-sync')

  step('pgs-back: a seek back shows the first subtitle again')
  await seekTo(page, player, video, (shown.from + shown.to) / 2)
  await expect.poll(() => inked(canvas), { timeout: 15_000, message: 'pixels again after the seek back' }).toBeGreaterThan(200)

  step('pgs-quality: after a quality change the subtitle is still drawn, in time')
  await openTab('Video quality')
  await page.getByRole('tabpanel', { name: 'Video quality' }).getByRole('menuitemradio').filter({ hasText: '720p' }).click()
  await expect.poll(() => video.evaluate((v) => v.videoHeight), { timeout: 60_000, message: 'the 720p picture' }).toBe(720)
  await seekTo(page, player, video, (shown.from + shown.to) / 2)
  await expect.poll(() => inked(canvas), { timeout: 20_000, message: 'pixels in the new stream' }).toBeGreaterThan(200)
  await page.mouse.move(5, 5)
  await evidence(page, 'pgs-quality')
  await seekTo(page, player, video, (blank.from + blank.to) / 2)
  await expect.poll(() => inked(canvas), { timeout: 15_000, message: 'no pixels in a gap of the new stream' }).toBe(0)
  await closePlayer()
}

/** Every display set of the track, from all its segments: `url` is one of them, as the player asked for it. */
async function wholeTrack(page, url, segments) {
  const base = url.slice(0, url.lastIndexOf('/') + 1)
  const name = (path) => path.slice(path.lastIndexOf('/') + 1)
  const load = async (file) => Buffer.from(await page.evaluate(async (u) => {
    const res = await fetch(u)
    if (!res.ok) throw new Error(`${u}: HTTP ${res.status}`)
    return Array.from(new Uint8Array(await res.arrayBuffer()))
  }, base + file))
  const playlist = String(await load(name(segments.playlist_url)))
  const sets = []
  let bytes = 0
  for (const [, index] of playlist.matchAll(/^(?:.*\/)?seg-(\d+)/gm)) {
    const body = await load(name(segments.segment_url).replace('{index}', index))
    bytes += body.length
    sets.push(...displaySets(body))
  }
  return { sets, bytes }
}

/** The presentation time (seconds) and the object count of each display set in a .sup document. */
function displaySets(buf) {
  const sets = []
  for (let at = 0; at + 13 <= buf.length;) {
    if (buf[at] !== 0x50 || buf[at + 1] !== 0x47) throw new Error(`not a PGS segment at byte ${at}`)
    const pts = buf.readUInt32BE(at + 2) / 90_000
    const type = buf[at + 10]
    const size = buf.readUInt16BE(at + 11)
    if (type === 0x16) sets.push({ t: pts, objects: buf[at + 13 + 10] }) // presentation composition: count at byte 10
    at += 13 + size
  }
  return sets
}

/** Brings the controls up: a mouse move over the middle of the picture. */
async function wake(page) {
  const { width, height } = page.viewportSize()
  await page.mouse.move(width / 2, height / 3)
  await page.mouse.move(width / 2 + 5, height / 3)
}

/** Seeks with the seek bar as a viewer clicks it, pauses, and waits until the picture is there. */
async function seekTo(page, player, video, seconds) {
  await wake(page)
  const bar = await player.getByRole('slider', { name: 'Seek' }).boundingBox()
  const duration = await video.evaluate((v) => v.duration)
  await page.mouse.click(bar.x + bar.width * (seconds / duration), bar.y + bar.height / 2)
  await player.locator('video').evaluate((v) => v.pause()) // as player-subtitle-size: the picture must stay
  await page.waitForFunction(() => { const v = document.querySelector('.pl-video'); return v && !v.seeking && v.readyState >= 2 })
}

/** The number of pixels the canvas shows. libpgs draws in a worker on an OffscreenCanvas; drawing the page's canvas
    onto another one reads what it shows. */
function inked(canvas) {
  return canvas.evaluate((c) => {
    const copy = document.createElement('canvas')
    copy.width = c.width
    copy.height = c.height
    const g = copy.getContext('2d', { willReadFrequently: true })
    g.drawImage(c, 0, 0)
    const px = g.getImageData(0, 0, copy.width, copy.height).data
    let n = 0
    for (let i = 3; i < px.length; i += 4) if (px[i] > 0) n++
    return n
  })
}
