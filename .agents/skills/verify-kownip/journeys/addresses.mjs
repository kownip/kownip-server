// Feature map: features/addresses.md. What an address opens, what Back does after a search result, and what the address of the player says.
// Run: node <skill>/bin/verify-kownip.mjs drive addresses [--phone]   (after `launch --fresh`)
const FILM = 'Track Test' // 20 seconds long, and without metadata

export default async function addresses({ page, app, expect, step, evidence, saveJson, api, phone }) {
  const viewer = await api('viewer')
  const films = (await viewer.get('/api/v1/libraries')).items.find((l) => l.name === 'Films')
  const film = films && (await viewer.get(`/api/v1/libraries/${films.id}/titles`)).items.find((t) => t.title === FILM)
  if (!film) throw new Error(`precondition: no movie ${FILM}; use launch --fresh`)
  await viewer.del(`/api/v1/items/${film.id}/progress`).catch(() => {})
  await page.setViewportSize(phone ? { width: 390, height: 844 } : { width: 1400, height: 860 })
  const player = page.locator('.pl[aria-label="Player"]')
  const video = player.locator('video')
  const press = (l) => (phone ? l.tap() : l.click())
  const place = () => page.evaluate(() => Number(new URLSearchParams(location.hash.split('?')[1]).get('t')))
  const plays = async () => {
    await expect(player).not.toHaveAttribute('data-opening', /.*/, { timeout: 60_000 })
    await expect(video).toHaveJSProperty('paused', false)
  }

  for (const [n, path] of ['/nope/there', `/movies/${film.id}`].entries()) {
    step(`adr-unknown: ${path.replace(film.id, '<id>')} says that there is no such page`)
    await page.goto(app(path))
    await expect(page.getByText('There is no such page.')).toBeVisible()
    await evidence(page, `adr-unknown-${n + 1}`)
    await press(page.getByRole('link', { name: 'Go to Home' }))
    await expect(page).toHaveURL(/#\/$/)
    await expect(page.getByText('There is no such page.')).toHaveCount(0)
  }

  step('adr-back: search finds a film without metadata; its card, Open; then Back goes to the results and to Home, each once')
  await page.goto(app('/'))
  await page.evaluate((q) => { location.hash = `/search?q=${q}` }, encodeURIComponent(FILM))
  await press(page.getByRole('region', { name: 'In your library', exact: true }).getByRole('button', { name: new RegExp(`^${FILM}`) }).first())
  await evidence(page, 'adr-back-card')
  await press(page.getByRole('dialog').getByRole('link', { name: 'Open', exact: true }))
  await expect(page).toHaveURL(/#\/title\//)
  await evidence(page, 'adr-back-title')
  await page.waitForTimeout(600)
  await page.goBack()
  await expect(page).toHaveURL(/#\/search\?q=/)
  await page.waitForTimeout(600)
  await expect(page.locator('dialog[open]')).toHaveCount(0)
  await evidence(page, 'adr-back-results')
  await page.goBack()
  await expect(page).toHaveURL(/#\/$/)

  step('adr-found-plays: the page that the result opens plays the film')
  await page.goForward()
  await page.goForward()
  await expect(page).toHaveURL(new RegExp(`#/title/${film.id}`))
  await press((phone ? page.getByRole('dialog', { name: FILM }) : page.getByRole('main')).getByRole('button', { name: 'Play', exact: true }))
  await plays()
  await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 30_000 }).toBeGreaterThan(1)
  await evidence(page, 'adr-found-plays')
  await page.goto('about:blank') // ends the player
  await page.waitForTimeout(500)
  await viewer.del(`/api/v1/items/${film.id}/progress`).catch(() => {})

  step('adr-name: a player opened by its address has the title while the stream still loads')
  const start = `**/api/v1/items/${film.id}/playback`
  let answer
  const held = new Promise((done) => { answer = done })
  await page.route(start, async (r) => { await held; await r.continue() }, { times: 1 })
  await page.goto(app(`/watch/${film.id}`))
  await expect(player.locator('.pl-load-name')).toHaveText(FILM)
  await expect(player).toHaveAttribute('data-opening', /.*/)
  await expect(player.getByText('Playing', { exact: true })).toHaveCount(0)
  await evidence(page, 'adr-name')
  answer()
  await plays()

  step('adr-esc: the place saved while "Close the player?" is open is in the address after Cancel, and a reload starts there')
  await video.evaluate((v) => { v.currentTime = 2 })
  await expect.poll(place).toBeGreaterThanOrEqual(2000)
  await player.focus()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('alertdialog', { name: 'Close the player?' })).toBeVisible()
  await video.evaluate((v) => { v.pause(); v.currentTime = 11 })
  await expect.poll(place).toBeGreaterThanOrEqual(11_000)
  await evidence(page, 'adr-esc-asks')
  await page.keyboard.press('Escape')
  await expect(page.getByRole('alertdialog')).toHaveCount(0)
  await page.waitForTimeout(600)
  expect(await place()).toBeGreaterThanOrEqual(11_000)
  await page.reload()
  await expect.poll(() => video.evaluate((v) => v.currentTime), { timeout: 60_000 }).toBeGreaterThanOrEqual(11)
  await evidence(page, 'adr-esc-reload')

  for (const saved of [8000, 0]) {
    step(`adr-past-end: ?t=99999999999 with ${saved ? 'a saved place' : 'nothing saved'} starts there and marks nothing watched`)
    await page.goto('about:blank') // ends the player, which saves its place once more
    await page.waitForTimeout(500)
    await viewer.del(`/api/v1/items/${film.id}/progress`).catch(() => {})
    if (saved) await viewer.put(`/api/v1/items/${film.id}/progress`, { position_ms: saved, duration_ms: 20_000 })
    const answered = page.waitForResponse((r) => r.url().endsWith(`/items/${film.id}/playback`) && r.ok())
    await page.goto(app(`/watch/${film.id}?t=99999999999`))
    const resume = (await (await answered).json()).resume_position_ms ?? 0
    await plays()
    const at = await video.evaluate((v) => v.currentTime)
    await video.evaluate((v) => v.pause())
    await page.waitForTimeout(800)
    const progress = await viewer.get(`/api/v1/items/${film.id}/progress`).catch(() => null)
    saveJson(`adr-past-end-${saved}`, { resume, at, progress })
    expect(at).toBeGreaterThanOrEqual(resume / 1000 - 0.1)
    expect(at).toBeLessThan(resume / 1000 + 8)
    expect(progress?.watched ?? false).toBe(false)
    await evidence(page, `adr-past-end-${saved}`)
  }
}
